//! Headless bot-match runner (botlib campaign M1 slice 1b).
//!
//! The Rust server host over the real game QVM, real botlib
//! through the M3.7 adapter (`sv_bot_rust.c`, host-linked by
//! build.rs), dedicated mode, no client and no renderer.
//! Unlike the M3.8 dry run this drives the product frame
//! path: `ServerHost::init` + `spawn` (the lifecycle state
//! machine, requests performed here as the binder shim
//! performs them) and `frame_entry` per 50 ms tick, so
//! dedicated bot-frame timing, ping calculation,
//! configstring settling, and the harness tick observer run
//! as in product. Per-tick bot rows come from that observer
//! (`Engine::harness_tick`); recording is purely additive
//! observation, nothing feeds back into the match.
//!
//! Assets come from a harness pack (`--pack`, a pk3 or an
//! extracted directory). The pk3 subset botlib and the game
//! read is extracted under `--out/pack` for botlib's C FS.
//! See README.md for the CLI and the record schema.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_uchar, c_void};
use std::path::{Path, PathBuf};
use std::time::Instant;

use runtime::engine::Composition;
use runtime::engine::server::{
    Address, BotTrapAnswer, BotWorld, Engine, EngineRequest, FileHandle, FrameExternal, FsSeek,
    FsWriteMode, HarnessTick, LifecycleFacts, LifecycleOutcome, PakChecksums, ResumeResult,
    ServerHost, SpawnKind, Step, Trap,
};

// ---- adapter FFI (sv_bot_rust.c), as in bot-dry-run ----

#[repr(C)]
struct BotCommand {
    client: c_int,
    command: [c_char; 1024],
}

#[repr(C)]
struct BotAnswer {
    value: c_int,
    has_exit: c_int,
    exit_text: [c_char; 2064],
    command_count: c_int,
    commands: [BotCommand; 64],
}

#[repr(C)]
#[derive(Default)]
struct BotTrace {
    all_solid: c_int,
    start_solid: c_int,
    fraction: f32,
    end_pos: [f32; 3],
    plane_dist: f32,
    plane_normal: [f32; 3],
    plane_sign_bits: u8,
    plane_type: u8,
    surface_flags: c_int,
    entity: c_int,
}

unsafe extern "C" {
    fn idt3_c_bot_init();
    fn idt3_c_bot_setup(world: *mut c_void) -> *const BotAnswer;
    fn idt3_c_bot_shutdown(world: *mut c_void) -> *const BotAnswer;
    fn idt3_c_bot_load_map(world: *mut c_void, name: *const c_char) -> *const BotAnswer;
    fn idt3_c_bot_trap(
        world: *mut c_void,
        args: *const c_int,
        guest: *mut c_uchar,
        mask: u32,
    ) -> *const BotAnswer;
    fn idt3_c_bot_spoil_goal(handle: c_int);
    fn idt3_c_bot_debug_polygon_create(color: c_int, points: c_int, pts: *const [f32; 3]) -> c_int;
    fn idt3_c_bot_debug_polygon_delete(id: c_int);
    fn idt3_match_set_cvar(name: *const c_char, value: *const c_char);
    fn idt3_match_set_rand_seed(seed: c_int);
}

// The world view dispatch hands the engine is a fat
// pointer; C carries one thin token, so the token is the
// address of a stack slot holding the fat pointer, valid
// for the call's span. Callbacks recover it from the
// token. (Bot-dry-run boxes the slot; at ~100 bot traps
// per bot per tick the allocation is measurable, and the
// stack slot has the same lifetime argument.)
fn with_world<R>(world: &mut dyn BotWorld, f: impl FnOnce(*mut c_void) -> R) -> R {
    // SAFETY: the slot outlives the adapter call `f` makes;
    // callbacks only fire inside it.
    let mut ptr: *mut (dyn BotWorld + 'static) =
        unsafe { std::mem::transmute(world as *mut dyn BotWorld) };
    f(&mut ptr as *mut _ as *mut c_void)
}

fn world_mut<'a>(token: *mut c_void) -> &'a mut dyn BotWorld {
    let ptr = unsafe { *(token as *const *mut (dyn BotWorld + 'static)) };
    unsafe { &mut *ptr }
}

fn vec3(p: *const f32) -> [f32; 3] {
    if p.is_null() {
        [0.0; 3]
    } else {
        unsafe { [*p, *p.add(1), *p.add(2)] }
    }
}

fn read_trace(out: *mut BotTrace, trace: runtime::engine::server::BspTrace) {
    unsafe {
        *out = BotTrace {
            all_solid: trace.all_solid as c_int,
            start_solid: trace.start_solid as c_int,
            fraction: trace.fraction,
            end_pos: trace.end_pos,
            plane_dist: trace.plane_dist,
            plane_normal: trace.plane_normal,
            plane_sign_bits: trace.plane_sign_bits,
            plane_type: trace.plane_type,
            surface_flags: trace.surface_flags,
            entity: trace.entity,
        };
    }
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_trace(
    world: *mut c_void,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    passent: c_int,
    contentmask: c_int,
    out: *mut BotTrace,
) {
    let trace = world_mut(world).trace(
        vec3(start),
        vec3(mins),
        vec3(maxs),
        vec3(end),
        passent,
        contentmask,
    );
    read_trace(out, trace);
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_entity_trace(
    world: *mut c_void,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    entnum: c_int,
    contentmask: c_int,
    out: *mut BotTrace,
) {
    let trace = world_mut(world).entity_trace(
        vec3(start),
        vec3(mins),
        vec3(maxs),
        vec3(end),
        entnum,
        contentmask,
    );
    read_trace(out, trace);
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_point_contents(world: *mut c_void, point: *const f32) -> c_int {
    world_mut(world).point_contents(vec3(point))
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_in_pvs(world: *mut c_void, p1: *const f32, p2: *const f32) -> c_int {
    world_mut(world).in_pvs(vec3(p1), vec3(p2)) as c_int
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_bsp_entity_data(
    world: *mut c_void,
    buffer: *mut c_char,
    size: c_int,
) -> c_int {
    let data = world_mut(world).bsp_entity_data();
    let n = data.len().min(size.max(0) as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), buffer as *mut u8, n);
        if n < size as usize {
            *buffer.add(n) = 0;
        }
    }
    data.len() as c_int
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_model_bounds(
    world: *mut c_void,
    modelnum: c_int,
    angles: *const f32,
    mins: *mut f32,
    maxs: *mut f32,
    origin: *mut f32,
) {
    let (lo, hi, org) = world_mut(world).model_bounds(modelnum, vec3(angles));
    unsafe {
        std::ptr::copy_nonoverlapping(lo.as_ptr(), mins, 3);
        std::ptr::copy_nonoverlapping(hi.as_ptr(), maxs, 3);
        std::ptr::copy_nonoverlapping(org.as_ptr(), origin, 3);
    }
}

fn c_string(bytes: &[c_char]) -> Vec<u8> {
    bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect()
}

fn settle(answer: *const BotAnswer) -> BotTrapAnswer {
    let answer = unsafe { &*answer };
    BotTrapAnswer {
        value: answer.value,
        exit: (answer.has_exit != 0).then(|| c_string(&answer.exit_text)),
        client_commands: answer.commands[..answer.command_count.max(0) as usize]
            .iter()
            .map(|cmd| (cmd.client.max(0) as usize, c_string(&cmd.command)))
            .collect(),
    }
}

// ---- configuration ----

const DEFAULT_ROSTER: [(&str, i32); 16] = [
    ("angelyss", 2),
    ("beret", 3),
    ("sarge", 4),
    ("penguin", 5),
    ("kyonshi", 3),
    ("ayumi", 4),
    ("major", 2),
    ("skelebot", 5),
    ("grunt", 3),
    // Slots 10-16 are OpenArena names from scripts/bots.txt
    // in the harness pack. The Q3 names previously here
    // (hunter, uriel, orbb, crash, doom, stripe, tankjr)
    // are absent from OA, so --bots 16 connected only 9.
    ("dark", 4),
    ("arachna", 2),
    ("gargoyle", 5),
    ("liz", 3),
    ("merman", 4),
    // (neko is in bots.txt but its chat file asks for
    // bots/Neko_i.c, capital N, absent from the pack on a
    // case-sensitive FS, so it never joins either.)
    ("tony", 2),
    ("sergei", 5),
];

#[derive(Clone, Debug, PartialEq)]
struct Config {
    map: String,
    seed: i32,
    ticks: u64,
    roster: Vec<(String, i32)>,
    pack: PathBuf,
    out: PathBuf,
    record: bool,
    lib_assignment: Vec<String>,
    gametype: Option<i32>,
    self_check: bool,
    verbose: bool,
    matches: u64,
    jobs: usize,
}

fn usage() -> &'static str {
    "usage: match-runner [--map NAME] [--seed N] [--ticks N] \
     [--bots N|name:skill,...] [--skills s,s,...] [--pack PK3|DIR] \
     [--out DIR] [--record per-tick|none] [--lib-assignment c,c,...] \
     [--gametype N] [--matches N] [--jobs J] [--self-check] [--verbose]"
}

fn parse_args(args: &[String]) -> Result<Config, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cfg = Config {
        map: "aggressor".into(),
        seed: 1337,
        ticks: 2400,
        roster: DEFAULT_ROSTER[..8]
            .iter()
            .map(|(n, s)| (n.to_string(), *s))
            .collect(),
        pack: root.join("dist/baseoa/harness.pk3"),
        out: PathBuf::from("harness/out/match-runner"),
        record: true,
        lib_assignment: Vec::new(),
        gametype: None,
        self_check: false,
        verbose: false,
        matches: 1,
        jobs: 1,
    };
    let mut bots: Option<String> = None;
    let mut skills: Option<Vec<i32>> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let mut value = || -> Result<String, String> {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value\n{}", usage()))
        };
        match arg {
            "--map" => cfg.map = value()?,
            "--seed" => cfg.seed = value()?.parse().map_err(|_| "--seed must be an integer")?,
            "--ticks" => {
                cfg.ticks = value()?
                    .parse()
                    .map_err(|_| "--ticks must be a positive integer")?
            }
            "--bots" => bots = Some(value()?),
            "--skills" => {
                skills = Some(
                    value()?
                        .split(',')
                        .map(|s| {
                            s.trim()
                                .parse::<i32>()
                                .map_err(|_| "--skills must be comma-separated integers")
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
            "--pack" => cfg.pack = PathBuf::from(value()?),
            "--out" => cfg.out = PathBuf::from(value()?),
            "--record" => {
                cfg.record = match value()?.as_str() {
                    "per-tick" => true,
                    "none" => false,
                    other => {
                        return Err(format!("--record must be per-tick or none, got {other:?}"));
                    }
                }
            }
            "--lib-assignment" => {
                cfg.lib_assignment = value()?
                    .split(',')
                    .map(|s| s.trim().to_ascii_lowercase())
                    .collect()
            }
            "--gametype" => {
                cfg.gametype = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--gametype must be an integer")?,
                )
            }
            "--matches" => {
                cfg.matches = value()?
                    .parse()
                    .map_err(|_| "--matches must be a positive integer")?
            }
            "--jobs" => {
                cfg.jobs = value()?
                    .parse()
                    .map_err(|_| "--jobs must be a positive integer")?
            }
            "--self-check" => cfg.self_check = true,
            "--verbose" => cfg.verbose = true,
            "--help" | "-h" => return Err(usage().into()),
            other => return Err(format!("unknown argument {other:?}\n{}", usage())),
        }
        i += 1;
    }
    if let Some(bots) = bots {
        if let Ok(count) = bots.parse::<usize>() {
            if count == 0 || count > DEFAULT_ROSTER.len() {
                return Err(format!("--bots count must be 1..={}", DEFAULT_ROSTER.len()));
            }
            cfg.roster = DEFAULT_ROSTER[..count]
                .iter()
                .map(|(n, s)| (n.to_string(), *s))
                .collect();
        } else {
            cfg.roster = bots
                .split(',')
                .map(|entry| {
                    let (name, skill) = entry
                        .split_once(':')
                        .ok_or_else(|| format!("--bots entry {entry:?} must be name:skill"))?;
                    Ok((
                        name.trim().to_string(),
                        skill
                            .trim()
                            .parse::<i32>()
                            .map_err(|_| format!("bad skill in {entry:?}"))?,
                    ))
                })
                .collect::<Result<_, String>>()?;
        }
    }
    if let Some(skills) = skills {
        if skills.len() != cfg.roster.len() {
            return Err(format!(
                "--skills has {} entries for {} bots",
                skills.len(),
                cfg.roster.len()
            ));
        }
        for (bot, skill) in cfg.roster.iter_mut().zip(skills) {
            bot.1 = skill;
        }
    }
    if cfg.lib_assignment.is_empty() {
        cfg.lib_assignment = vec!["c".into(); cfg.roster.len()];
    }
    validate(&cfg)?;
    Ok(cfg)
}

fn validate(cfg: &Config) -> Result<(), String> {
    if cfg.map.is_empty()
        || !cfg
            .map
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("bad map name {:?}", cfg.map));
    }
    if cfg.ticks == 0 {
        return Err("--ticks must be positive".into());
    }
    if cfg.matches == 0 {
        return Err("--matches must be positive".into());
    }
    if cfg.jobs == 0 {
        return Err("--jobs must be positive".into());
    }
    if cfg.matches > 10_000 {
        return Err("--matches must be at most 10000".into());
    }
    if cfg.jobs > 256 {
        return Err("--jobs must be at most 256".into());
    }
    if cfg.self_check && cfg.matches > 1 {
        return Err(
            "--self-check and --matches > 1 do not combine; self-check one match, then sweep"
                .into(),
        );
    }
    if cfg.roster.is_empty() || cfg.roster.len() > 16 {
        return Err("roster must have 1..=16 bots".into());
    }
    for (name, skill) in &cfg.roster {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("bad bot name {name:?}"));
        }
        if !(1..=5).contains(skill) {
            return Err(format!("skill for {name} must be 1..=5, got {skill}"));
        }
    }
    if cfg.lib_assignment.len() != cfg.roster.len() {
        return Err(format!(
            "--lib-assignment has {} entries for {} bots",
            cfg.lib_assignment.len(),
            cfg.roster.len()
        ));
    }
    for lib in &cfg.lib_assignment {
        match lib.as_str() {
            "c" | "rust" => {}
            other => {
                return Err(format!(
                    "unknown lib {other:?} in --lib-assignment (want c or rust)"
                ));
            }
        }
    }
    Ok(())
}

impl Config {
    fn gametype(&self) -> i32 {
        self.gametype
            .unwrap_or(if self.map.contains("ctf") { 4 } else { 0 })
    }
    /// Canonical argument list, for --self-check children.
    fn to_args(&self, out: &Path) -> Vec<String> {
        let roster = self
            .roster
            .iter()
            .map(|(n, s)| format!("{n}:{s}"))
            .collect::<Vec<_>>()
            .join(",");
        vec![
            "--map".into(),
            self.map.clone(),
            "--seed".into(),
            self.seed.to_string(),
            "--ticks".into(),
            self.ticks.to_string(),
            "--bots".into(),
            roster,
            "--pack".into(),
            self.pack.display().to_string(),
            "--out".into(),
            out.display().to_string(),
            "--record".into(),
            if self.record {
                "per-tick".into()
            } else {
                "none".into()
            },
            "--lib-assignment".into(),
            self.lib_assignment.join(","),
            "--gametype".into(),
            self.gametype().to_string(),
        ]
    }
}

// ---- pack handling ----

/// Reads one file out of a pk3 through the vfs crate, as
/// bot-dry-run does.
fn read_pk3(bytes: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    let tail = &bytes[bytes.len().saturating_sub(vfs::TAIL)..];
    let directory = vfs::Directory::locate(tail, bytes.len() as u32)?;
    let records = &bytes[directory.offset as usize..];
    let pack = vfs::Pack::new(&directory, records, 0);
    let extent = pack.find(name)?;
    let mut file = vfs::PackedFile::new(extent);
    let mut out = vec![0u8; extent.size as usize];
    let mut done = 0;
    loop {
        let progress = file.read(&mut out[done..]).ok()?;
        done += progress.written;
        match progress.needs {
            None => break,
            Some(request) => {
                let start = request.offset as usize;
                let end = start + request.length as usize;
                file.supply(&bytes[start..end.min(bytes.len())]);
            }
        }
        if done >= out.len() {
            break;
        }
    }
    out.truncate(done);
    Some(out)
}

/// Entry names from a pk3 central directory.
fn pk3_names(bytes: &[u8]) -> Result<Vec<String>, String> {
    // End of central directory: scan the tail for PK\x05\x06.
    let tail_start = bytes.len().saturating_sub(65_557);
    let mut eocd = None;
    for at in (tail_start..bytes.len().saturating_sub(21)).rev() {
        if &bytes[at..at + 4] == b"PK\x05\x06" {
            eocd = Some(at);
            break;
        }
    }
    let eocd = eocd.ok_or("pack is not a pk3 (no zip end-of-directory)")?;
    let count = u16::from_le_bytes(bytes[eocd + 10..eocd + 12].try_into().unwrap()) as usize;
    let mut at = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        if bytes.get(at..at + 4) != Some(b"PK\x01\x02".as_slice()) {
            return Err("pack central directory is malformed".into());
        }
        let name_len = u16::from_le_bytes(bytes[at + 28..at + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(bytes[at + 30..at + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(bytes[at + 32..at + 34].try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(&bytes[at + 46..at + 46 + name_len]).into_owned();
        names.push(name);
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(names)
}

/// Resolves --pack to an extracted directory botlib's C FS
/// and the game FS can read. A directory pack is used as-is;
/// a pk3 is extracted (the subset the game and botlib read)
/// under `<out>/pack`, refreshed when the pk3 size changes.
fn prepare_pack(cfg: &Config) -> Result<PathBuf, String> {
    let needed = [
        format!("maps/{}.bsp", cfg.map),
        format!("maps/{}.aas", cfg.map),
        "vm/qagame.qvm".to_string(),
    ];
    if cfg.pack.is_dir() {
        for name in &needed {
            if !cfg.pack.join(name).exists() {
                return Err(format!(
                    "pack directory {} lacks {name} (map {:?} not in pack?)",
                    cfg.pack.display(),
                    cfg.map
                ));
            }
        }
        return Ok(cfg.pack.clone());
    }
    if !cfg.pack.is_file() {
        return Err(format!(
            "pack {} does not exist; build the harness pack first \
             (python3 tools/make-harness-pack.py) or pass --pack",
            cfg.pack.display()
        ));
    }
    let bytes = std::fs::read(&cfg.pack)
        .map_err(|e| format!("cannot read pack {}: {e}", cfg.pack.display()))?;
    let names = pk3_names(&bytes)?;
    for name in &needed {
        if !names.iter().any(|n| n == name) {
            return Err(format!(
                "pack {} lacks {name} (map {:?} not in pack?)",
                cfg.pack.display(),
                cfg.map
            ));
        }
    }
    let dir = cfg.out.join("pack");
    let marker = dir.join(".extracted");
    let stamp = format!("{}:{}", cfg.pack.display(), bytes.len());
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(stamp.as_str())
        && needed.iter().all(|n| dir.join(n).exists())
    {
        return Ok(dir);
    }
    let keep = |name: &str| {
        name.starts_with("botfiles/")
            || name.starts_with("scripts/")
            || name == needed[0]
            || name == needed[1]
            || name == needed[2]
            || name == "default.cfg"
    };
    for name in names.iter().filter(|n| keep(n)) {
        let data = read_pk3(&bytes, name.as_bytes())
            .ok_or_else(|| format!("cannot extract {name} from pack"))?;
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        std::fs::write(&path, data).map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    std::fs::write(&marker, stamp).map_err(|e| format!("write {}: {e}", marker.display()))?;
    Ok(dir)
}

/// Bot names declared in scripts/bots.txt, lowercased.
/// The game claims an addbot for an unknown name and the
/// bot then never joins, so roster names are validated
/// against the pack before any match starts.
fn parse_bots_txt(text: &str) -> std::collections::BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            match (parts.next(), parts.next()) {
                (Some("name"), Some(name)) => Some(name.to_ascii_lowercase()),
                _ => None,
            }
        })
        .collect()
}

fn validate_roster_against_pack(cfg: &Config, fs_root: &Path) -> Result<(), String> {
    let path = fs_root.join("scripts/bots.txt");
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {} for roster validation: {e}", path.display()))?;
    let known = parse_bots_txt(&text);
    if known.is_empty() {
        return Err(format!("{} declares no bots", path.display()));
    }
    let invalid: Vec<&str> = cfg
        .roster
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !known.contains(&name.to_ascii_lowercase()))
        .collect();
    if !invalid.is_empty() {
        return Err(format!(
            "unknown bot name(s) {}: not in scripts/bots.txt in the pack \
             ({} bots declared); the game would claim addbot and the bot \
             would never join",
            invalid.join(", "),
            known.len()
        ));
    }
    Ok(())
}

// ---- engine: fake services, real botlib, record sink ----

struct Record {
    writer: Option<std::io::BufWriter<std::fs::File>>,
    per_tick: bool,
    /// False during roster warmup frames: tick 1 of the
    /// record is the first match tick.
    recording: bool,
    tick: u64,
    hash: u64,
    scores: BTreeMap<usize, i32>,
    deaths: BTreeMap<usize, i32>,
    path_units: BTreeMap<usize, f64>,
    last_origin: BTreeMap<usize, [f32; 3]>,
    guest_hash: u64,
    /// Schema 2: last entity-event tuple per entity id, so
    /// `ev` rows record event changes (the EV_* field persists
    /// in entityState; the toggle bits distinguish repeats).
    prev_events: BTreeMap<usize, (i32, i32, i32, i32, i32)>,
    /// Schema 2: last ET_ITEM state per entity id for `item`
    /// change rows (pickup/respawn/drop/flag state).
    prev_items: BTreeMap<usize, (i32, i32, i32, [i32; 3])>,
}

impl Record {
    fn line(&mut self, line: &str) {
        for byte in line.bytes() {
            self.hash ^= u64::from(byte);
            self.hash = self.hash.wrapping_mul(0x100000001b3);
        }
        self.hash ^= 0x0a;
        self.hash = self.hash.wrapping_mul(0x100000001b3);
        if let Some(writer) = &mut self.writer {
            let _ = writer.write_all(line.as_bytes());
            let _ = writer.write_all(b"\n");
        }
    }
}

fn f1(v: f32) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    format!("{v:.1}")
}

fn vec3_json(v: [f32; 3]) -> String {
    format!("[{},{},{}]", f1(v[0]), f1(v[1]), f1(v[2]))
}

fn arr16_json(v: [i32; 16]) -> String {
    let parts: Vec<String> = v.iter().map(i32::to_string).collect();
    format!("[{}]", parts.join(","))
}

// ---- mixed-lib dispatch adapters (botlib campaign M3) ----
//
// With any rust slot, botlib traps go through
// bots::dispatch::BotDispatch: per-slot routing, world-global
// fan-out, handle mapping. The assignment is indexed by client
// seat; bots join staggered in roster order with no human
// clients, so roster order is seat order. All-C runs construct
// no dispatch at all and keep the pure C path byte for byte.
//
// Both adapters hold the world as a raw pointer because
// dispatch calls the host and the C backend alternately, never
// nested: C callbacks and Rust host queries both need
// &mut dyn BotWorld inside one trap call, and the guest slice
// dispatch marshals through is borrowed from the same world.
// Uses are sequential, as with with_world above.

struct RunnerBotHost {
    world: *mut (dyn BotWorld + 'static),
    fs_root: PathBuf,
    commands: Vec<(i32, String)>,
}

impl RunnerBotHost {
    fn world(&mut self) -> &mut dyn BotWorld {
        // SAFETY: see the adapters note above; the pointer is
        // the live world of the trap call in progress.
        unsafe { &mut *self.world }
    }
}

impl bots::instance::FileLoader for RunnerBotHost {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        // The instance already prepends botfiles/; names come
        // from pack data, so keep reads inside the pack root
        // as the C FS does.
        let path = Path::new(filename);
        if path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::RootDir
            )
        }) {
            return None;
        }
        std::fs::read(self.fs_root.join(path)).ok()
    }
}

fn host_trace(trace: runtime::engine::server::BspTrace) -> bots::instance::HostTrace {
    bots::instance::HostTrace {
        all_solid: trace.all_solid,
        start_solid: trace.start_solid,
        fraction: trace.fraction,
        end_pos: trace.end_pos,
        plane_dist: trace.plane_dist,
        plane_normal: trace.plane_normal,
        surface_flags: trace.surface_flags,
        entity: trace.entity,
    }
}

impl bots::instance::BotHost for RunnerBotHost {
    fn trace(
        &mut self,
        start: [f32; 3],
        mins: Option<[f32; 3]>,
        maxs: Option<[f32; 3]>,
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> bots::instance::HostTrace {
        // Null bounds are a zero box, matching the C adapter's
        // vec3(NULL) reading.
        host_trace(self.world().trace(
            start,
            mins.unwrap_or([0.0; 3]),
            maxs.unwrap_or([0.0; 3]),
            end,
            pass_entity,
            content_mask,
        ))
    }
    fn entity_trace(
        &mut self,
        start: [f32; 3],
        mins: Option<[f32; 3]>,
        maxs: Option<[f32; 3]>,
        end: [f32; 3],
        entity: i32,
        content_mask: i32,
    ) -> bots::instance::HostTrace {
        host_trace(self.world().entity_trace(
            start,
            mins.unwrap_or([0.0; 3]),
            maxs.unwrap_or([0.0; 3]),
            end,
            entity,
            content_mask,
        ))
    }
    fn point_contents(&mut self, point: [f32; 3]) -> i32 {
        self.world().point_contents(point)
    }
    fn in_pvs(&mut self, p1: [f32; 3], p2: [f32; 3]) -> bool {
        self.world().in_pvs(p1, p2)
    }
    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.world().bsp_entity_data()
    }
    fn model_bounds(&mut self, model: i32, angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        self.world().model_bounds(model, angles)
    }
    fn client_command(&mut self, client: i32, command: &str) {
        // Dispatch captures per-trap commands itself; this
        // collects any issued outside a trap (setup, load map)
        // so none are dropped.
        self.commands.push((client, command.to_string()));
    }
}

struct RunnerCBackend {
    world: Option<*mut (dyn BotWorld + 'static)>,
    /// A C botlib exit (Com_Error) has no slot in
    /// DispatchAnswer; it is held here and merged into the
    /// BotTrapAnswer the guest sees, never dropped.
    exit: Option<Vec<u8>>,
}

impl RunnerCBackend {
    fn convert(&mut self, answer: BotTrapAnswer) -> bots::dispatch::DispatchAnswer {
        if self.exit.is_none() {
            self.exit = answer.exit;
        }
        bots::dispatch::DispatchAnswer {
            value: answer.value,
            client_commands: answer
                .client_commands
                .into_iter()
                .map(|(client, command)| {
                    (
                        client as i32,
                        String::from_utf8_lossy(&command).into_owned(),
                    )
                })
                .collect(),
        }
    }
    fn with<R>(&mut self, f: impl FnOnce(*mut c_void) -> R) -> R {
        let world = self.world.expect("C backend used without a world");
        // SAFETY: see the adapters note above.
        with_world(unsafe { &mut *world }, f)
    }
}

impl bots::dispatch::CBackend for RunnerCBackend {
    fn trap(&mut self, args: &[i32; 16], guest: &mut [u8]) -> bots::dispatch::DispatchAnswer {
        let mask = guest.len().saturating_sub(1) as u32;
        let guest = guest.as_mut_ptr();
        let answer = self
            .with(|token| settle(unsafe { idt3_c_bot_trap(token, args.as_ptr(), guest, mask) }));
        self.convert(answer)
    }
    fn setup(&mut self) -> bots::dispatch::DispatchAnswer {
        let answer = self.with(|token| settle(unsafe { idt3_c_bot_setup(token) }));
        self.convert(answer)
    }
    fn shutdown(&mut self) -> bots::dispatch::DispatchAnswer {
        let answer = self.with(|token| settle(unsafe { idt3_c_bot_shutdown(token) }));
        self.convert(answer)
    }
    fn load_map(&mut self, name: &str) -> bots::dispatch::DispatchAnswer {
        let name = CString::new(name).unwrap_or_default();
        let answer =
            self.with(|token| settle(unsafe { idt3_c_bot_load_map(token, name.as_ptr()) }));
        self.convert(answer)
    }
    fn spoil_goal(&mut self, handle: i32) {
        unsafe { idt3_c_bot_spoil_goal(handle) }
    }
}

fn dispatch_answer(
    answer: bots::dispatch::DispatchAnswer,
    host: RunnerBotHost,
    c: RunnerCBackend,
) -> BotTrapAnswer {
    let mut client_commands: Vec<(usize, Vec<u8>)> = answer
        .client_commands
        .into_iter()
        .map(|(client, command)| (client.max(0) as usize, command.into_bytes()))
        .collect();
    client_commands.extend(
        host.commands
            .into_iter()
            .map(|(client, command)| (client.max(0) as usize, command.into_bytes())),
    );
    BotTrapAnswer {
        value: answer.value,
        exit: c.exit,
        client_commands,
    }
}

struct MatchEngine {
    now: i32,
    fs_root: PathBuf,
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    open: BTreeMap<u32, (Vec<u8>, usize)>,
    next_handle: u32,
    bot_traps: usize,
    usercmds: usize,
    fs_misses: Vec<String>,
    record: Record,
    verbose: bool,
    /// Mixed-lib dispatch; None on all-C runs, which keep the
    /// pure C path exactly as before M3.
    dispatch: Option<bots::dispatch::BotDispatch>,
}

impl MatchEngine {
    fn dispatch_adapters(&self, world: &mut dyn BotWorld) -> (RunnerBotHost, RunnerCBackend) {
        // SAFETY: the adapters live only for this trap call;
        // the 'static bound is the same fiction with_world
        // uses for the C token.
        let world: *mut (dyn BotWorld + 'static) =
            unsafe { std::mem::transmute(world as *mut dyn BotWorld) };
        (
            RunnerBotHost {
                world,
                fs_root: self.fs_root.clone(),
                commands: Vec::new(),
            },
            RunnerCBackend {
                world: Some(world),
                exit: None,
            },
        )
    }
}

impl Engine for MatchEngine {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn milliseconds(&mut self) -> i32 {
        self.now
    }
    fn send_packet(&mut self, _to: &Address, _packet: &[u8]) {}
    fn netchan_transmit(&mut self, _seat: usize, _message: &[u8]) {}
    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> (bool, usize) {
        (false, 0)
    }
    fn netchan_process(&mut self, _seat: usize, _packet: &[u8], _message: &mut Vec<u8>) -> bool {
        true
    }
    fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)> {
        if !self.files.contains_key(name) {
            let path = self.fs_root.join(String::from_utf8_lossy(name).as_ref());
            match std::fs::read(path) {
                Ok(data) => {
                    self.files.insert(name.to_vec(), data);
                }
                Err(_) => {
                    let shown = String::from_utf8_lossy(name).into_owned();
                    if !self.fs_misses.contains(&shown) {
                        if self.verbose {
                            eprintln!("fs miss: {shown}");
                        }
                        self.fs_misses.push(shown);
                    }
                    return None;
                }
            }
        }
        let len = self.files[name].len();
        self.next_handle += 1;
        let raw = self.next_handle;
        self.open.insert(raw, (name.to_vec(), 0));
        Some((FileHandle::new(raw), len))
    }
    fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> i32 {
        let Some((name, pos)) = self.open.get_mut(&file.raw()) else {
            return 0;
        };
        let data = &self.files[name];
        let n = buffer.len().min(data.len().saturating_sub(*pos));
        buffer[..n].copy_from_slice(&data[*pos..*pos + n]);
        *pos += n;
        n as i32
    }
    fn fs_write(&mut self, _file: FileHandle, bytes: &[u8]) -> usize {
        bytes.len()
    }
    fn fs_close(&mut self, file: FileHandle) {
        self.open.remove(&file.raw());
    }
    fn fs_checksums(&mut self) -> PakChecksums {
        PakChecksums::default()
    }
    fn fs_open_write(&mut self, name: &[u8], _mode: FsWriteMode) -> Option<FileHandle> {
        self.next_handle += 1;
        let raw = self.next_handle;
        self.files.entry(name.to_vec()).or_default();
        self.open.insert(raw, (name.to_vec(), 0));
        Some(FileHandle::new(raw))
    }
    fn fs_seek(&mut self, file: FileHandle, offset: i32, origin: FsSeek) -> i32 {
        if let Some((name, pos)) = self.open.get_mut(&file.raw()) {
            let len = self.files[name].len() as i64;
            let base = match origin {
                FsSeek::Set => 0,
                FsSeek::Cur => *pos as i64,
                FsSeek::End => len,
            };
            *pos = (base + offset as i64).clamp(0, len) as usize;
        }
        0
    }
    fn fs_file_list(&mut self, _path: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        Vec::new()
    }
    fn bot_trap(&mut self, world: &mut dyn BotWorld, trap: &Trap) -> BotTrapAnswer {
        self.bot_traps += 1;
        let mut args = [0 as c_int; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        if self.dispatch.is_none() {
            let guest = world.guest_data();
            let mask = guest.len().saturating_sub(1) as u32;
            let guest = guest.as_mut_ptr();
            return with_world(world, |token| {
                settle(unsafe { idt3_c_bot_trap(token, args.as_ptr(), guest, mask) })
            });
        }
        let (mut host, mut c) = self.dispatch_adapters(world);
        let guest = world.guest_data();
        let dispatch = self.dispatch.as_mut().expect("checked above");
        match dispatch.trap(&mut host, &mut c, &args, guest) {
            Ok(answer) => dispatch_answer(answer, host, c),
            // Never silently fall back to C: an uncovered trap
            // or bad handle is a defect and ends the match.
            Err(error) => panic!("botlib dispatch failed on trap {}: {error:?}", trap.number),
        }
    }
    fn bot_setup(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        if self.dispatch.is_none() {
            return with_world(world, |token| settle(unsafe { idt3_c_bot_setup(token) }));
        }
        let (mut host, mut c) = self.dispatch_adapters(world);
        let answer = self
            .dispatch
            .as_mut()
            .expect("checked above")
            .setup(&mut host, &mut c);
        dispatch_answer(answer, host, c)
    }
    fn bot_shutdown(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        if self.dispatch.is_none() {
            return with_world(world, |token| settle(unsafe { idt3_c_bot_shutdown(token) }));
        }
        let (host, mut c) = self.dispatch_adapters(world);
        let answer = self
            .dispatch
            .as_mut()
            .expect("checked above")
            .shutdown(&mut c);
        dispatch_answer(answer, host, c)
    }
    fn bot_load_map(&mut self, world: &mut dyn BotWorld, name: &[u8]) -> BotTrapAnswer {
        if self.dispatch.is_none() {
            let name = CString::new(name).unwrap_or_default();
            return with_world(world, |token| {
                settle(unsafe { idt3_c_bot_load_map(token, name.as_ptr()) })
            });
        }
        let name = String::from_utf8_lossy(name).into_owned();
        let (mut host, mut c) = self.dispatch_adapters(world);
        let answer = self
            .dispatch
            .as_mut()
            .expect("checked above")
            .load_map(&mut host, &mut c, &name);
        dispatch_answer(answer, host, c)
    }
    fn harness_game_trap(&mut self, _trap: &Trap, _ret: i32, _guest: &mut [u8]) -> Option<i32> {
        None
    }
    fn bot_spoil_goal(&mut self, handle: i32) {
        match &mut self.dispatch {
            // The handle is dispatch-issued in mixed mode;
            // route by owner so a Rust goal is spoiled in Rust.
            Some(dispatch) => {
                let mut c = RunnerCBackend {
                    world: None,
                    exit: None,
                };
                dispatch.spoil_goal(handle, &mut c);
            }
            None => unsafe { idt3_c_bot_spoil_goal(handle) },
        }
    }
    fn harness_usercmd(&mut self, _seat: usize, _bot: bool, _cmd: &mut server::UserCmd) {
        self.usercmds += 1;
    }
    fn harness_entity_fault(&mut self, _bots: &[usize]) -> Option<usize> {
        None
    }
    /// Purely additive observation: rows are recorded, the
    /// return is always the no-fault pair, and nothing here
    /// mutates match state. stats[0] is health, stats[4]
    /// armor, persistant[0] score, persistant[8] deaths
    /// (bg_public.h stat/pers enums, missionpack layout).
    fn harness_tick(&mut self, tick: &HarnessTick) -> (i32, i32) {
        let record = &mut self.record;
        record.guest_hash = tick.game_memory_hash;
        for player in tick.players.iter().filter(|p| p.bot) {
            record.scores.insert(player.seat, player.persistant[0]);
            record.deaths.insert(player.seat, player.persistant[8]);
        }
        if !record.recording {
            return (0, 0);
        }
        record.tick += 1;
        let tick_no = record.tick;
        for player in tick.players.iter().filter(|p| p.bot) {
            record.scores.insert(player.seat, player.persistant[0]);
            record.deaths.insert(player.seat, player.persistant[8]);
            if let Some(last) = record.last_origin.insert(player.seat, player.origin) {
                let d = ((player.origin[0] - last[0]).powi(2)
                    + (player.origin[1] - last[1]).powi(2)
                    + (player.origin[2] - last[2]).powi(2))
                .sqrt();
                // Teleports and respawns are not travel.
                if d < 200.0 {
                    *record.path_units.entry(player.seat).or_default() += f64::from(d);
                }
            }
            if record.per_tick {
                // Schema 2 full player row: ammo, powerup
                // expiry array (flags ride it), stats,
                // persistant (score/hits/team/attacker/
                // captures), weapon_state, e_flags, pmove.
                let line = format!(
                    "{{\"t\":\"bot\",\"tick\":{tick_no},\"c\":{},\"o\":{},\"v\":{},\"a\":{},\
                     \"hp\":{},\"armor\":{},\"weap\":{},\"score\":{},\"ammo\":{},\"pw\":{},\
                     \"stats\":{},\"pers\":{},\"ws\":{},\"ef\":{},\"pm\":{},\"pmf\":{},\"ge\":{}}}",
                    player.seat,
                    vec3_json(player.origin),
                    vec3_json(player.velocity),
                    vec3_json(player.angles),
                    player.stats[0],
                    player.stats[4],
                    player.weapon,
                    player.persistant[0],
                    arr16_json(player.ammo),
                    arr16_json(player.powerups),
                    arr16_json(player.stats),
                    arr16_json(player.persistant),
                    player.weapon_state,
                    player.e_flags,
                    player.pm_type,
                    player.pm_flags,
                    player.ground_entity,
                );
                record.line(&line);
            }
        }
        if record.per_tick {
            // Schema 2 entity event rows, change-only: an
            // entity's EV_* field persists until replaced, and
            // EV_EVENT_BITS toggle on repeats, so a tuple
            // change is a new event. ET_EVENTS+n temp entities
            // encode the event in e_type. event_parm carries
            // means-of-death (EV_OBITUARY, with other=victim,
            // other2=killer) and item modelindex (pickups).
            let mut seen = std::collections::BTreeSet::new();
            for e in &tick.entities {
                seen.insert(e.id);
                // Temp entities encode ET_EVENTS(13)+event in
                // e_type (toggle bits included); other entities
                // carry EV_* in the event field.
                let et = e.e_type & !0x300;
                let ev = if et >= 13 { et - 13 } else { e.event & !0x300 };
                if ev != 0 {
                    let key = (
                        e.e_type,
                        e.event,
                        e.event_parm,
                        e.other_entity,
                        e.other_entity2,
                    );
                    if record.prev_events.get(&e.id) != Some(&key) {
                        record.prev_events.insert(e.id, key);
                        let line = format!(
                            "{{\"t\":\"ev\",\"tick\":{tick_no},\"id\":{},\"et\":{},\"ev\":{},\
                             \"parm\":{},\"other\":{},\"other2\":{},\"model\":{},\"weap\":{},\
                             \"owner\":{},\"client\":{},\"o\":{}}}",
                            e.id,
                            e.e_type,
                            ev,
                            e.event_parm,
                            e.other_entity,
                            e.other_entity2,
                            e.model_index,
                            e.weapon,
                            e.owner,
                            e.client_num,
                            vec3_json(e.origin),
                        );
                        record.line(&line);
                    }
                }
                if e.e_type == 2 {
                    // ET_ITEM state changes: pickup (EF_NODRAW
                    // set), respawn, dropped flag/weapon.
                    // Origin only keys flag items (34/35/46):
                    // dropped weapons bounce and would spam rows.
                    let o = if matches!(e.model_index, 34 | 35 | 46) {
                        [e.origin[0] as i32, e.origin[1] as i32, e.origin[2] as i32]
                    } else {
                        [0, 0, 0]
                    };
                    let key = (e.model_index, e.e_flags, e.model_index2, o);
                    if record.prev_items.get(&e.id) != Some(&key) {
                        record.prev_items.insert(e.id, key);
                        let line = format!(
                            "{{\"t\":\"item\",\"tick\":{tick_no},\"id\":{},\"model\":{},\
                             \"model2\":{},\"ef\":{},\"o\":{}}}",
                            e.id,
                            e.model_index,
                            e.model_index2,
                            e.e_flags,
                            vec3_json(e.origin),
                        );
                        record.line(&line);
                    }
                }
            }
            record.prev_events.retain(|id, _| seen.contains(id));
            record.prev_items.retain(|id, _| seen.contains(id));
        }
        (0, 0)
    }
    fn bot_debug_polygon_create(&mut self, color: i32, points: &[[f32; 3]]) -> i32 {
        unsafe { idt3_c_bot_debug_polygon_create(color, points.len() as c_int, points.as_ptr()) }
    }
    fn bot_debug_polygon_delete(&mut self, id: i32) {
        unsafe { idt3_c_bot_debug_polygon_delete(id) }
    }
}

// ---- driving the host ----

type Host = ServerHost;

/// The concrete services behind the host's `dyn Engine`.
fn engine_mut(host: &mut Host) -> &mut MatchEngine {
    host.engine_mut()
        .as_any_mut()
        .downcast_mut::<MatchEngine>()
        .expect("the match runner composes MatchEngine")
}

fn drain_console(host: &mut Host, verbose: bool) -> Result<(), String> {
    for line in host.take_trap_console() {
        let text = String::from_utf8_lossy(&line).trim().to_string();
        if text.is_empty() {
            continue;
        }
        if verbose {
            eprintln!("console: {text}");
        }
        if text.starts_with("addbot") {
            host.game_command(text.as_bytes())
                .map_err(|f| format!("addbot fault: {f:?}"))?;
        }
    }
    Ok(())
}

/// Performs one lifecycle/frame request as the binder shim
/// would, returning the resume result when the pending
/// sequence is waiting for one.
fn perform(
    host: &mut Host,
    request: EngineRequest,
    fs_root: &Path,
    verbose: bool,
) -> Result<Option<ResumeResult>, String> {
    match request {
        EngineRequest::ClientMapLoading
        | EngineRequest::ClientShutdownAll
        | EngineRequest::HunkClear
        | EngineRequest::HunkSetMark
        | EngineRequest::JoinMulticast
        | EngineRequest::LeaveMulticast
        | EngineRequest::MasterShutdown
        | EngineRequest::ClientDisconnect
        | EngineRequest::ObserverSetup
        | EngineRequest::FsRestart { .. } => Ok(Some(ResumeResult::Completed)),
        EngineRequest::CmLoadMap { map } => {
            let map = String::from_utf8_lossy(&map).into_owned();
            let bsp_path = fs_root.join(format!("maps/{map}.bsp"));
            let bsp = std::fs::read(&bsp_path)
                .map_err(|e| format!("cannot read {}: {e}", bsp_path.display()))?;
            // CM_LoadMap's checksum is the whole-file block
            // checksum (cm_load.c:621); spawn writes it to
            // sv_mapChecksum and botlib validates the AAS
            // header against it.
            let checksum = vfs::block_checksum(bsp.iter().copied()) as i32;
            let mut space = server::Space::default();
            space
                .load(&bsp, &mut collision::Scratch::default())
                .map_err(|e| format!("BSP load failed: {e:?}"))?;
            let entity_string = space.entity_bytes().unwrap_or_default().to_vec();
            host.set_space(space);
            Ok(Some(ResumeResult::MapLoaded {
                checksum,
                entity_string,
            }))
        }
        EngineRequest::RunCommand { command, .. } => {
            for line in command.split(|b| *b == b'\n') {
                let text = String::from_utf8_lossy(line).trim().to_string();
                if text.is_empty() {
                    continue;
                }
                if verbose {
                    eprintln!("command: {text}");
                }
                if text.starts_with("addbot") {
                    host.game_command(text.as_bytes())
                        .map_err(|f| format!("addbot fault: {f:?}"))?;
                }
                // rehashbans and kin: no-ops headless.
            }
            Ok(host.sequence_pending().then_some(ResumeResult::Completed))
        }
        EngineRequest::RaiseDrop(message) => Err(format!("server dropped: {message}")),
        EngineRequest::RaiseFatal(message) => Err(format!("server fatal: {message}")),
        other => Err(format!("unexpected engine request: {other:?}")),
    }
}

fn run_lifecycle(
    host: &mut Host,
    mut outcome: LifecycleOutcome,
    fs_root: &Path,
    verbose: bool,
) -> Result<(), String> {
    for _ in 0..64 {
        if verbose {
            for line in &outcome.console {
                eprint!("{}", String::from_utf8_lossy(line));
            }
        }
        match outcome.step {
            Step::Done => return Ok(()),
            Step::Request(request) => match perform(host, request, fs_root, verbose)? {
                Some(result) => outcome = host.resume(result),
                None => return Ok(()),
            },
        }
    }
    Err("lifecycle sequence did not settle".into())
}

fn run_match(cfg: &Config) -> Result<String, String> {
    let wall = Instant::now();
    std::fs::create_dir_all(&cfg.out).map_err(|e| format!("mkdir {}: {e}", cfg.out.display()))?;
    let fs_root = prepare_pack(cfg)?;
    validate_roster_against_pack(cfg, &fs_root)?;
    // SAFETY: single-threaded tool; set before any botlib
    // FS call reads it.
    unsafe { std::env::set_var("IDT3_MATCH_FS_ROOT", &fs_root) };

    let record_path = cfg.out.join("record.jsonl");
    let writer = std::fs::File::create(&record_path)
        .map_err(|e| format!("create {}: {e}", record_path.display()))?;
    let engine = MatchEngine {
        now: 0,
        fs_root: fs_root.clone(),
        files: BTreeMap::new(),
        open: BTreeMap::new(),
        next_handle: 0,
        bot_traps: 0,
        usercmds: 0,
        fs_misses: Vec::new(),
        record: Record {
            writer: Some(std::io::BufWriter::new(writer)),
            per_tick: cfg.record,
            recording: false,
            tick: 0,
            hash: 0xcbf29ce484222325,
            scores: BTreeMap::new(),
            deaths: BTreeMap::new(),
            path_units: BTreeMap::new(),
            last_origin: BTreeMap::new(),
            guest_hash: 0,
            prev_events: BTreeMap::new(),
            prev_items: BTreeMap::new(),
        },
        verbose: cfg.verbose,
        dispatch: cfg.lib_assignment.iter().any(|lib| lib == "rust").then(|| {
            // Rust botlib gets its own stream off --seed,
            // distinct from the game and C botlib streams.
            bots::dispatch::BotDispatch::new(
                bots::instance::BotLibInstance::new(bots::rng::BotRng::new(
                    u64::from(cfg.seed as u32) ^ 0x7275_7374,
                )),
                cfg.lib_assignment.iter().map(|lib| lib == "rust").collect(),
            )
        }),
    };
    let mut host = ServerHost::new(
        Composition {
            server: Some(runtime::qagame::new),
            client: None,
        },
        Box::new(engine),
    );
    // As the live host: trap recording is unbounded and
    // would dominate a long match.
    host.set_record_traps(false);

    // Seed both random streams from --seed: the game RNG
    // through GAME_INIT's random_seed (LifecycleFacts
    // milliseconds, sv_game.c:905) and botlib's stream
    // through the stub, with the harness ledger's LCG.
    unsafe {
        for (name, value) in [("bot_maxdebugpolys", "1024"), ("bot_enable", "1")] {
            let name = CString::new(name).unwrap();
            let value = CString::new(value).unwrap();
            idt3_match_set_cvar(name.as_ptr(), value.as_ptr());
        }
        idt3_match_set_rand_seed(cfg.seed);
        idt3_c_bot_init();
    }

    let facts = LifecycleFacts {
        dedicated: true,
        standalone: false,
        running: false,
        max_clients: 16,
        max_clients_modified: false,
        frame_time: 0,
        milliseconds: cfg.seed,
        checksum_rand: [
            (cfg.seed as u32)
                .wrapping_mul(1664525)
                .wrapping_add(1013904223),
            (cfg.seed as u32 ^ 0x626f7473).wrapping_mul(1664525),
        ],
        pure: false,
        bot_enable: true,
        killserver: 0,
        error_entered: false,
        // Host trig, as bot-dry-run: the wasm product uses
        // musl's, so native matches are not bit-identical
        // to Wasm matches. Determinism within this tool is
        // what --self-check proves.
        trig: |angle| (angle.sin(), angle.cos()),
        atan2: f64::atan2,
        real_time: 0,
        real_time_fields: [0; 9],
        harness_seed: cfg.seed,
    };
    let outcome = host.init(&facts);
    run_lifecycle(&mut host, outcome, &fs_root, cfg.verbose)?;

    // The identical cvar set every run, so guest cvar
    // handles never shift between runs. timescale is
    // registered by common in the product (default 1);
    // without it the frame reads 0 and ticks floor to
    // 1 ms, running game time fifty times slow.
    for (name, value) in [
        ("timescale", "1"),
        ("sv_fps", "20"),
        ("sv_pure", "0"),
        ("sv_maxclients", "16"),
        ("fraglimit", "0"),
        ("timelimit", "0"),
        ("bot_enable", "1"),
        ("bot_minplayers", "0"),
    ] {
        let console = host.console_mut();
        let mut out = std::mem::take(&mut console.out);
        console
            .cvars
            .set(name.as_bytes(), Some(value.as_bytes()), true, &mut out);
        console.out = out;
    }

    let roster_json: Vec<String> = cfg
        .roster
        .iter()
        .zip(&cfg.lib_assignment)
        .map(|((name, skill), lib)| {
            format!("{{\"name\":\"{name}\",\"skill\":{skill},\"lib\":\"{lib}\"}}")
        })
        .collect();
    engine_mut(&mut host).record.line(&format!(
        "{{\"t\":\"meta\",\"schema\":2,\"map\":\"{}\",\"seed\":{},\"ticks\":{},\
         \"gametype\":{},\"record\":\"{}\",\"roster\":[{}]}}",
        cfg.map,
        cfg.seed,
        cfg.ticks,
        cfg.gametype(),
        if cfg.record { "per-tick" } else { "none" },
        roster_json.join(","),
    ));

    let order = server::MapOrder {
        single_player: false,
        cheats: false,
        kick_bots: false,
        gametype: Some(cfg.gametype()),
    };
    let outcome = host.spawn(cfg.map.as_bytes(), order, SpawnKind::Ordered, &facts);
    run_lifecycle(&mut host, outcome, &fs_root, cfg.verbose)?;
    drain_console(&mut host, cfg.verbose)?;

    let frame_ext = FrameExternal {
        dedicated: 1,
        cl_paused: false,
        heartbeat_public: false,
        masters: Vec::new(),
        master_names: Vec::new(),
        heartbeat_message: Vec::new(),
        serverinfo: None,
        systeminfo: None,
    };
    let frame_no = std::cell::Cell::new(0i32);
    let run_frames = |host: &mut Host, count: u64| -> Result<u64, String> {
        let mut ticks = 0;
        for _ in 0..count {
            frame_no.set(frame_no.get() + 1);
            engine_mut(host).now = frame_no.get() * 50;
            let outcome = host
                .frame_entry(50, &frame_ext)
                .map_err(|f| format!("frame fault: {f:?}"))?;
            ticks += u64::from(outcome.ticks.max(0) as u32);
            if cfg.verbose {
                for line in &outcome.console {
                    eprint!("{}", String::from_utf8_lossy(&line.text));
                }
            }
            if let Step::Request(request) = outcome.step
                && let Some(result) = perform(host, request, &fs_root, cfg.verbose)?
            {
                let outcome = host.resume(result);
                run_lifecycle(host, outcome, &fs_root, cfg.verbose)?;
            }
            drain_console(host, cfg.verbose)?;
        }
        Ok(ticks)
    };

    // Bots join staggered, five frames apart, as the Wasm
    // harness configs add them. Warmup frames are not
    // counted in --ticks.
    for (index, (name, skill)) in cfg.roster.iter().enumerate() {
        let team = if cfg.gametype() == 4 {
            if index % 2 == 0 { "red" } else { "blue" }
        } else {
            "free"
        };
        let cmd = format!("addbot {name} {skill} {team} 0");
        let claimed = host
            .game_command(cmd.as_bytes())
            .map_err(|f| format!("addbot fault: {f:?}"))?;
        if !claimed {
            return Err(format!("addbot {name} was not claimed by the game"));
        }
        drain_console(&mut host, cfg.verbose)?;
        run_frames(&mut host, 5)?;
    }

    {
        let engine = engine_mut(&mut host);
        let connected = engine.record.scores.len();
        if connected != cfg.roster.len() {
            let names: Vec<&str> = cfg.roster.iter().map(|(n, _)| n.as_str()).collect();
            return Err(format!(
                "roster {} asked for {} bots but {connected} connected;                  an unknown bot name is claimed by the game and then never joins                  (check the name against scripts/bots.txt in the pack)",
                names.join(","),
                cfg.roster.len()
            ));
        }
        engine.bot_traps = 0;
        engine.usercmds = 0;
        engine.record.recording = true;
    }
    let sim = Instant::now();
    let mut ticks_done = 0u64;
    while ticks_done < cfg.ticks {
        ticks_done += run_frames(&mut host, 1)?;
        if frame_no.get() > (cfg.ticks as i32) * 4 + 1000 {
            return Err("frames are not producing server ticks".into());
        }
    }
    let sim_s = sim.elapsed().as_secs_f64();
    let wall_s = wall.elapsed().as_secs_f64();

    let engine = engine_mut(&mut host);
    // The record hash covers meta and rows; fold the final
    // guest hash in so --record none still self-checks the
    // match outcome, not just the header.
    let guest_hash = engine.record.guest_hash;
    for byte in guest_hash.to_le_bytes() {
        engine.record.hash ^= u64::from(byte);
        engine.record.hash = engine.record.hash.wrapping_mul(0x100000001b3);
    }
    let seats: Vec<usize> = engine.record.scores.keys().copied().collect();
    let scores: Vec<i32> = seats.iter().map(|s| engine.record.scores[s]).collect();
    let deaths: Vec<i32> = seats.iter().map(|s| engine.record.deaths[s]).collect();
    let path: Vec<String> = seats
        .iter()
        .map(|s| {
            format!(
                "{:.0}",
                engine.record.path_units.get(s).copied().unwrap_or(0.0)
            )
        })
        .collect();
    let dispatch_json = match &engine.dispatch {
        Some(dispatch) => {
            let stats = dispatch.stats();
            format!(
                ",\"dispatch\":{{\"rust_served\":{},\"c_served\":{},\
                 \"world_fanout\":{},\"pc_served\":{},\"character_loads\":{}}}",
                stats.rust_served,
                stats.c_served,
                stats.world_fanout,
                stats.pc_served,
                stats.character_loads,
            )
        }
        None => String::new(),
    };
    let summary = format!(
        "{{\"t\":\"summary\",\"ticks\":{},\"scores\":{:?},\"deaths\":{:?},\
         \"score_sum\":{},\"bot_traps\":{},\"usercmds\":{},\
         \"guest_hash\":\"{:016x}\",\"record_hash\":\"{:016x}\",\
         \"path_units\":[{}],\"sim_s\":{:.3},\"ticks_per_s\":{:.0},\"wall_s\":{:.3}{}}}",
        ticks_done,
        scores,
        deaths,
        scores.iter().sum::<i32>(),
        engine.bot_traps,
        engine.usercmds,
        guest_hash,
        engine.record.hash,
        path.join(","),
        sim_s,
        ticks_done as f64 / sim_s,
        wall_s,
        dispatch_json,
    );
    if let Some(writer) = &mut engine.record.writer {
        let _ = writer.write_all(summary.as_bytes());
        let _ = writer.write_all(b"\n");
        let _ = writer.flush();
    }
    if cfg.verbose && !engine.fs_misses.is_empty() {
        eprintln!("fs misses: {:?}", engine.fs_misses);
    }
    Ok(summary)
}

fn self_check(cfg: &Config) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut hashes = Vec::new();
    let mut summaries = Vec::new();
    for run in ["run1", "run2"] {
        let out = cfg.out.join(run);
        let output = std::process::Command::new(&exe)
            .args(cfg.to_args(&out))
            .env("MATCH_RUNNER_CHILD", "1")
            .output()
            .map_err(|e| format!("spawn self-check child: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "self-check {run} failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let summary = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let hash = summary
            .split("\"record_hash\":\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .ok_or("child summary lacks record_hash")?
            .to_string();
        hashes.push(hash);
        summaries.push(summary);
    }
    if hashes[0] != hashes[1] {
        return Err(format!(
            "self-check mismatch: run1 record_hash {} != run2 {}",
            hashes[0], hashes[1]
        ));
    }
    Ok(format!(
        "{{\"t\":\"self-check\",\"record_hash\":\"{}\",\"runs\":2,\"summary\":{}}}",
        hashes[0], summaries[0]
    ))
}

// ---- sweep mode ----
//
// Each match is a separate child process re-execing this
// binary in single-match mode, never a thread: C botlib is
// a process singleton with global state (one aasworld, one
// routing cache, handle tables), so process isolation is
// the correctness boundary. Seed derivation is base seed
// plus match index (wrapping i32), recorded in each
// match's meta and in the aggregate summary.

fn sweep_seed(base: i32, index: u64) -> i32 {
    base.wrapping_add(index as i32)
}

fn json_string_field<'a>(json: &'a str, field: &str) -> Option<&'a str> {
    json.split(&format!("\"{field}\":\""))
        .nth(1)?
        .split('"')
        .next()
}

fn json_number_field(json: &str, field: &str) -> Option<f64> {
    let rest = json.split(&format!("\"{field}\":")).nth(1)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-' || c == '.'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn json_array_field(json: &str, field: &str) -> Option<String> {
    let rest = json.split(&format!("\"{field}\":[")).nth(1)?;
    let end = rest.find(']')?;
    Some(format!("[{}]", &rest[..end]))
}

struct SweepChild {
    index: u64,
    seed: i32,
    out: PathBuf,
    child: std::process::Child,
    started: Instant,
}

fn run_sweep(cfg: &Config) -> Result<String, String> {
    let wall = Instant::now();
    std::fs::create_dir_all(&cfg.out).map_err(|e| format!("mkdir {}: {e}", cfg.out.display()))?;
    // Extract the pack once, shared read-only by children,
    // instead of once per match.
    let fs_root = prepare_pack(cfg)?;
    validate_roster_against_pack(cfg, &fs_root)?;
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let jobs = cfg.jobs.min(cfg.matches as usize).max(1);

    let mut next = 0u64;
    let mut running: Vec<SweepChild> = Vec::new();
    // index -> aggregate row JSON
    let mut rows: BTreeMap<u64, String> = BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    let mut totals = [0f64; 5]; // ticks, score_sum, deaths, bot_traps, usercmds

    while next < cfg.matches || !running.is_empty() {
        while next < cfg.matches && running.len() < jobs {
            let index = next;
            next += 1;
            let seed = sweep_seed(cfg.seed, index);
            let out = cfg.out.join(format!("match-{index:04}"));
            if let Err(e) = std::fs::create_dir_all(&out) {
                failures.push(format!(
                    "match {index} (seed {seed}): mkdir {}: {e}",
                    out.display()
                ));
                rows.insert(index, format!(
                    "{{\"index\":{index},\"seed\":{seed},\"status\":\"failed\",\"error\":\"mkdir failed\"}}"
                ));
                continue;
            }
            let mut child_cfg = cfg.clone();
            child_cfg.seed = seed;
            child_cfg.pack = fs_root.clone();
            child_cfg.matches = 1;
            child_cfg.jobs = 1;
            child_cfg.self_check = false;
            let stdout = std::fs::File::create(out.join("summary.json"));
            let stderr = std::fs::File::create(out.join("stderr.log"));
            let (stdout, stderr) = match (stdout, stderr) {
                (Ok(a), Ok(b)) => (a, b),
                _ => {
                    failures.push(format!(
                        "match {index} (seed {seed}): cannot create output files in {}",
                        out.display()
                    ));
                    rows.insert(index, format!(
                        "{{\"index\":{index},\"seed\":{seed},\"status\":\"failed\",\"error\":\"output files\"}}"
                    ));
                    continue;
                }
            };
            match std::process::Command::new(&exe)
                .args(child_cfg.to_args(&out))
                .env("MATCH_RUNNER_CHILD", "1")
                .stdout(stdout)
                .stderr(stderr)
                .spawn()
            {
                Ok(child) => running.push(SweepChild {
                    index,
                    seed,
                    out,
                    child,
                    started: Instant::now(),
                }),
                Err(e) => {
                    failures.push(format!("match {index} (seed {seed}): spawn failed: {e}"));
                    rows.insert(index, format!(
                        "{{\"index\":{index},\"seed\":{seed},\"status\":\"failed\",\"error\":\"spawn failed\"}}"
                    ));
                }
            }
        }
        let mut finished = Vec::new();
        for (slot, entry) in running.iter_mut().enumerate() {
            match entry.child.try_wait() {
                Ok(Some(status)) => finished.push((slot, Some(status))),
                Ok(None) => {}
                Err(e) => {
                    failures.push(format!(
                        "match {} (seed {}): wait failed: {e}",
                        entry.index, entry.seed
                    ));
                    finished.push((slot, None));
                }
            }
        }
        if finished.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        // Remove finished entries back to front.
        finished.sort_by_key(|(slot, _)| std::cmp::Reverse(*slot));
        for (slot, status) in finished {
            let entry = running.remove(slot);
            let wall_s = entry.started.elapsed().as_secs_f64();
            let record = entry.out.join("record.jsonl");
            let summary_text =
                std::fs::read_to_string(entry.out.join("summary.json")).unwrap_or_default();
            let summary = summary_text.trim();
            let parsed = json_string_field(summary, "record_hash").map(|hash| {
                (
                    hash.to_string(),
                    json_string_field(summary, "guest_hash")
                        .unwrap_or_default()
                        .to_string(),
                    json_array_field(summary, "scores").unwrap_or_else(|| "[]".into()),
                    json_array_field(summary, "deaths").unwrap_or_else(|| "[]".into()),
                    json_number_field(summary, "score_sum").unwrap_or(0.0),
                    json_number_field(summary, "ticks").unwrap_or(0.0),
                    json_number_field(summary, "ticks_per_s").unwrap_or(0.0),
                    json_number_field(summary, "bot_traps").unwrap_or(0.0),
                    json_number_field(summary, "usercmds").unwrap_or(0.0),
                )
            });
            if status.is_some_and(|s| s.success())
                && record.exists()
                && let Some((hash, guest, scores, deaths, score_sum, ticks, tps, traps, cmds)) =
                    parsed
            {
                let deaths_sum: f64 = deaths
                    .trim_matches(['[', ']'])
                    .split(',')
                    .filter_map(|v| v.trim().parse::<f64>().ok())
                    .sum();
                totals[0] += ticks;
                totals[1] += score_sum;
                totals[2] += deaths_sum;
                totals[3] += traps;
                totals[4] += cmds;
                rows.insert(
                    entry.index,
                    format!(
                        "{{\"index\":{},\"seed\":{},\"status\":\"ok\",\"out\":\"match-{:04}\",\
                         \"record\":\"match-{:04}/record.jsonl\",\
                         \"scores\":{scores},\"deaths\":{deaths},\"score_sum\":{score_sum:.0},\
                         \"record_hash\":\"{hash}\",\"guest_hash\":\"{guest}\",\
                         \"ticks\":{ticks:.0},\"ticks_per_s\":{tps:.0},\"wall_s\":{wall_s:.3}}}",
                        entry.index, entry.seed, entry.index, entry.index,
                    ),
                );
                continue;
            }
            let reason = if let Some(status) = status.filter(|s| !s.success()) {
                format!("child exited {status}")
            } else if status.is_none() {
                "wait failed".to_string()
            } else if !record.exists() {
                "record.jsonl missing".to_string()
            } else {
                "summary unparseable".to_string()
            };
            failures.push(format!(
                "match {} (seed {}): {reason}; see {}",
                entry.index,
                entry.seed,
                entry.out.join("stderr.log").display()
            ));
            rows.insert(
                entry.index,
                format!(
                    "{{\"index\":{},\"seed\":{},\"status\":\"failed\",\"out\":\"match-{:04}\",\
                 \"error\":\"{reason}\",\"wall_s\":{wall_s:.3}}}",
                    entry.index, entry.seed, entry.index,
                ),
            );
        }
    }

    let completed = rows
        .values()
        .filter(|r| r.contains("\"status\":\"ok\""))
        .count();
    let roster_json = cfg
        .roster
        .iter()
        .zip(&cfg.lib_assignment)
        .map(|((name, skill), lib)| {
            format!("{{\"name\":\"{name}\",\"skill\":{skill},\"lib\":\"{lib}\"}}")
        })
        .collect::<Vec<_>>()
        .join(",");
    let aggregate = format!(
        "{{\"t\":\"sweep-summary\",\"schema\":2,\"map\":\"{}\",\"base_seed\":{},\
         \"seed_derivation\":\"base+index\",\"ticks\":{},\"gametype\":{},\
         \"record\":\"{}\",\"roster\":[{roster_json}],\"matches\":{},\"jobs\":{},\
         \"completed\":{completed},\"failed\":{},\"wall_s\":{:.3},\
         \"totals\":{{\"ticks\":{:.0},\"score_sum\":{:.0},\"deaths\":{:.0},\
         \"bot_traps\":{:.0},\"usercmds\":{:.0}}},\"per_match\":[{}]}}",
        cfg.map,
        cfg.seed,
        cfg.ticks,
        cfg.gametype(),
        if cfg.record { "per-tick" } else { "none" },
        cfg.matches,
        jobs,
        failures.len(),
        wall.elapsed().as_secs_f64(),
        totals[0],
        totals[1],
        totals[2],
        totals[3],
        totals[4],
        rows.values().cloned().collect::<Vec<_>>().join(","),
    );
    let aggregate_path = cfg.out.join("sweep-summary.json");
    std::fs::write(&aggregate_path, format!("{aggregate}\n"))
        .map_err(|e| format!("write {}: {e}", aggregate_path.display()))?;
    if failures.is_empty() {
        Ok(aggregate)
    } else {
        Err(format!(
            "sweep: {} of {} matches failed: {}; aggregate at {}",
            failures.len(),
            cfg.matches,
            failures.join("; "),
            aggregate_path.display()
        ))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = match parse_args(&args) {
        Ok(cfg) => cfg,
        Err(message) => {
            eprintln!("match-runner: {message}");
            std::process::exit(2);
        }
    };
    let result = if std::env::var_os("MATCH_RUNNER_CHILD").is_some() {
        run_match(&cfg)
    } else if cfg.matches > 1 {
        run_sweep(&cfg)
    } else if cfg.self_check {
        self_check(&cfg)
    } else {
        run_match(&cfg)
    };
    match result {
        Ok(summary) => println!("{summary}"),
        Err(message) => {
            eprintln!("match-runner: {message}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_are_the_spike_roster() {
        let cfg = parse_args(&[]).unwrap();
        assert_eq!(cfg.map, "aggressor");
        assert_eq!(cfg.roster.len(), 8);
        assert_eq!(cfg.lib_assignment, vec!["c".to_string(); 8]);
        assert_eq!(cfg.gametype(), 0);
    }

    #[test]
    fn roster_and_skills_parse() {
        let cfg = parse_args(&args(&["--bots", "sarge:4,grunt:2"])).unwrap();
        assert_eq!(cfg.roster, vec![("sarge".into(), 4), ("grunt".into(), 2)]);
        let cfg = parse_args(&args(&["--bots", "4", "--skills", "5,5,5,5"])).unwrap();
        assert!(cfg.roster.iter().all(|(_, s)| *s == 5));
        assert!(parse_args(&args(&["--bots", "4", "--skills", "5,5"])).is_err());
    }

    #[test]
    fn rust_lib_slots_parse() {
        let cfg = parse_args(&args(&["--bots", "2", "--lib-assignment", "c,rust"])).unwrap();
        assert_eq!(
            cfg.lib_assignment,
            vec!["c".to_string(), "rust".to_string()]
        );
        assert!(parse_args(&args(&["--lib-assignment", "c"])).is_err());
        assert!(parse_args(&args(&["--bots", "2", "--lib-assignment", "c,go"])).is_err());
    }

    #[test]
    fn bad_configs_are_rejected() {
        assert!(parse_args(&args(&["--map", "../etc"])).is_err());
        assert!(parse_args(&args(&["--ticks", "0"])).is_err());
        assert!(parse_args(&args(&["--bots", "sarge:9"])).is_err());
        assert!(parse_args(&args(&["--record", "sometimes"])).is_err());
        assert!(parse_args(&args(&["--nope"])).is_err());
    }

    #[test]
    fn sweep_args_parse_and_validate() {
        let cfg = parse_args(&args(&["--matches", "50", "--jobs", "8"])).unwrap();
        assert_eq!(cfg.matches, 50);
        assert_eq!(cfg.jobs, 8);
        assert!(parse_args(&args(&["--matches", "0"])).is_err());
        assert!(parse_args(&args(&["--jobs", "0"])).is_err());
        assert!(parse_args(&args(&["--matches", "6", "--self-check"])).is_err());
        // jobs > matches is fine; concurrency caps at matches.
        assert!(parse_args(&args(&["--matches", "2", "--jobs", "8"])).is_ok());
    }

    #[test]
    fn sweep_seed_is_base_plus_index() {
        assert_eq!(sweep_seed(1337, 0), 1337);
        assert_eq!(sweep_seed(1337, 49), 1386);
        assert_eq!(sweep_seed(i32::MAX, 1), i32::MIN);
    }

    #[test]
    fn default_roster_names_exist_in_oa_bots_txt() {
        // Fixture: names in scripts/bots.txt in the harness
        // pack (OpenArena), lowercased. The Q3 names that
        // used to occupy slots 10-16 are absent here, which
        // is why --bots 16 connected only 9.
        let oa = [
            "angelyss",
            "dark",
            "murielle",
            "nekoyss",
            "tanisha",
            "rai",
            "arachna",
            "assassin",
            "ghost",
            "ayumi",
            "jenna",
            "beret",
            "headcrash",
            "morgan",
            "gargoyle",
            "broadklin",
            "cyber-garg",
            "kyonshi",
            "liz",
            "major",
            "merman",
            "neko",
            "penguin",
            "sarge",
            "andriy",
            "grism",
            "sergei",
            "skelebot",
            "metalbot",
            "grunt",
            "s_marine",
            "sorceress",
            "tony",
        ];
        for (name, _) in DEFAULT_ROSTER {
            assert!(oa.contains(&name), "{name} not in OA bots.txt fixture");
        }
        let cfg = parse_args(&args(&["--bots", "16"])).unwrap();
        assert_eq!(cfg.roster.len(), 16);
    }

    #[test]
    fn bots_txt_parse_and_roster_validation() {
        let known = parse_bots_txt(
            "// comment\n{\nname\t\tAngelyss\nmodel\tangelyss\n}\n\
             {\nname\t\tGrunt\nmodel\t\tsmarine\n}\n",
        );
        assert!(known.contains("angelyss"));
        assert!(known.contains("grunt"));
        assert_eq!(known.len(), 2);
    }

    #[test]
    fn ctf_map_defaults_to_ctf_gametype() {
        let cfg = parse_args(&args(&["--map", "oa_ctf2"])).unwrap();
        assert_eq!(cfg.gametype(), 4);
    }
}
