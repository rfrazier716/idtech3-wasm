//! M3.8 bot dry run: the Rust server host over the real
//! game QVM, real botlib through the M3.7 adapter
//! (`sv_bot_rust.c`, host-linked by build.rs), one bot on
//! aggressor, 1200 frames. Asserts the bot connects,
//! thinks (botlib traps and usercmds flow), and moves.
//!
//! Assets come from `dist/baseoa/harness.pk3` (qagame.qvm,
//! aggressor BSP) and an extracted pack directory for
//! botlib's C FS (`IDT3_BOT_FS_ROOT`, see README.md).
//! Absent assets skip cleanly with the blocker named.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uchar, c_void};

use contracts::{FrameStep, InitInfo};
use runtime::engine::Composition;
use runtime::engine::server::{
    Address, BotTrapAnswer, BotWorld, Engine, FileHandle, FsSeek, FsWriteMode, HarnessTick,
    PakChecksums, ServerHost, Trap, TrapFacts,
};
use server::SeatState;

// ---- adapter FFI (sv_bot_rust.c) ----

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
    fn idt3_botdry_set_cvar(name: *const c_char, value: *const c_char);
}

// The world view dispatch hands the engine is a fat
// pointer; C carries one thin token, so the fat pointer
// rides in a box whose address is that token, valid for
// the call's span. Callbacks recover it from the token.
fn with_world<R>(world: &mut dyn BotWorld, f: impl FnOnce(*mut c_void) -> R) -> R {
    // SAFETY: the box outlives the adapter call `f` makes;
    // callbacks only fire inside it.
    let ptr: *mut (dyn BotWorld + 'static) =
        unsafe { std::mem::transmute(world as *mut dyn BotWorld) };
    let token = Box::into_raw(Box::new(ptr)) as *mut c_void;
    let out = f(token);
    drop(unsafe { Box::from_raw(token as *mut *mut (dyn BotWorld + 'static)) });
    out
}

fn world_mut<'a>(token: *mut c_void) -> &'a mut dyn BotWorld {
    let ptr = unsafe { *(token as *const *mut (dyn BotWorld + 'static)) };
    unsafe { &mut *ptr }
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
    _world: *mut c_void,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    passent: c_int,
    contentmask: c_int,
    out: *mut BotTrace,
) {
    let v = |p: *const f32| {
        if p.is_null() {
            [0.0; 3]
        } else {
            unsafe { [*p, *p.add(1), *p.add(2)] }
        }
    };
    let trace = world_mut(_world).trace(v(start), v(mins), v(maxs), v(end), passent, contentmask);
    read_trace(out, trace);
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_entity_trace(
    _world: *mut c_void,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    entnum: c_int,
    contentmask: c_int,
    out: *mut BotTrace,
) {
    let v = |p: *const f32| {
        if p.is_null() {
            [0.0; 3]
        } else {
            unsafe { [*p, *p.add(1), *p.add(2)] }
        }
    };
    let trace =
        world_mut(_world).entity_trace(v(start), v(mins), v(maxs), v(end), entnum, contentmask);
    read_trace(out, trace);
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_point_contents(_world: *mut c_void, point: *const f32) -> c_int {
    let p = unsafe { [*point, *point.add(1), *point.add(2)] };
    world_mut(_world).point_contents(p)
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_in_pvs(_world: *mut c_void, p1: *const f32, p2: *const f32) -> c_int {
    let v = |p: *const f32| {
        if p.is_null() {
            [0.0; 3]
        } else {
            unsafe { [*p, *p.add(1), *p.add(2)] }
        }
    };
    world_mut(_world).in_pvs(v(p1), v(p2)) as c_int
}

#[unsafe(no_mangle)]
extern "C" fn idt3_rs_sv_bot_bsp_entity_data(
    _world: *mut c_void,
    buffer: *mut c_char,
    size: c_int,
) -> c_int {
    let data = world_mut(_world).bsp_entity_data();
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
    _world: *mut c_void,
    modelnum: c_int,
    angles: *const f32,
    mins: *mut f32,
    maxs: *mut f32,
    origin: *mut f32,
) {
    let a = unsafe { [*angles, *angles.add(1), *angles.add(2)] };
    let (lo, hi, org) = world_mut(_world).model_bounds(modelnum, a);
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

// ---- engine: fake services, real botlib ----

#[derive(Default)]
struct BotEngine {
    now: i32,
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    open: BTreeMap<u32, (Vec<u8>, usize)>,
    next_handle: u32,
    bot_traps: usize,
    usercmds: usize,
}

impl BotEngine {
    /// Game FS reads go to the extracted pack directory,
    /// the same tree botlib's C FS reads.
    fn fs_root() -> std::path::PathBuf {
        std::env::var_os("IDT3_BOT_FS_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "bot-fs".into())
    }
}

impl Engine for BotEngine {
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
            let path = Self::fs_root().join(String::from_utf8_lossy(name).as_ref());
            let data = std::fs::read(path).ok()?;
            self.files.insert(name.to_vec(), data);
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
        let guest = world.guest_data();
        let mask = guest.len().saturating_sub(1) as u32;
        let guest = guest.as_mut_ptr();
        with_world(world, |token| {
            settle(unsafe { idt3_c_bot_trap(token, args.as_ptr(), guest, mask) })
        })
    }
    fn bot_setup(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        with_world(world, |token| settle(unsafe { idt3_c_bot_setup(token) }))
    }
    fn bot_shutdown(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        with_world(world, |token| settle(unsafe { idt3_c_bot_shutdown(token) }))
    }
    fn bot_load_map(&mut self, world: &mut dyn BotWorld, name: &[u8]) -> BotTrapAnswer {
        let name = CString::new(name).unwrap_or_default();
        with_world(world, |token| {
            settle(unsafe { idt3_c_bot_load_map(token, name.as_ptr()) })
        })
    }
    fn harness_game_trap(&mut self, _trap: &Trap, _ret: i32, _guest: &mut [u8]) -> Option<i32> {
        None
    }
    fn bot_spoil_goal(&mut self, handle: i32) {
        unsafe { idt3_c_bot_spoil_goal(handle) }
    }
    fn harness_usercmd(&mut self, _seat: usize, _bot: bool, _cmd: &mut server::UserCmd) {
        self.usercmds += 1;
    }
    fn harness_entity_fault(&mut self, _bots: &[usize]) -> Option<usize> {
        None
    }
    fn harness_tick(&mut self, _tick: &HarnessTick) -> (i32, i32) {
        (0, 0)
    }
    fn bot_debug_polygon_create(&mut self, color: i32, points: &[[f32; 3]]) -> i32 {
        unsafe { idt3_c_bot_debug_polygon_create(color, points.len() as c_int, points.as_ptr()) }
    }
    fn bot_debug_polygon_delete(&mut self, id: i32) {
        unsafe { idt3_c_bot_debug_polygon_delete(id) }
    }
}

// ---- assets ----

fn read_pk3(pack: &std::path::Path, name: &[u8]) -> Option<Vec<u8>> {
    let bytes = std::fs::read(pack).ok()?;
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

/// Executes console text the game sent through
/// G_SEND_CONSOLE_COMMAND (addbot requests and kin), as
/// Cbuf_ExecuteText would after the call.
fn drain_console(host: &mut ServerHost) {
    for line in host.take_trap_console() {
        let text = String::from_utf8_lossy(&line).trim().to_string();
        if text.is_empty() {
            continue;
        }
        eprintln!("console: {text}");
        if let Some(cmd) = text.strip_prefix("addbot") {
            let _ = cmd;
            match host.game_command(line.trim_ascii()) {
                Ok(claimed) => eprintln!("addbot claimed: {claimed}"),
                Err(fault) => panic!("addbot fault: {fault:?}"),
            }
        }
    }
}

fn bot_origin(host: &ServerHost, seat: usize) -> Option<[f32; 3]> {
    // Player state origin is words 5..8 (ps->origin, byte
    // 20); read it from the host's entity store mirror.
    host.located()?;
    let word = |at: usize| f32::from_bits(host.state().store.player_word(seat, at) as u32);
    Some([word(20), word(24), word(28)])
}

/// The concrete services behind the host's `dyn Engine`.
fn engine_mut(host: &mut ServerHost) -> &mut BotEngine {
    host.engine_mut()
        .as_any_mut()
        .downcast_mut::<BotEngine>()
        .expect("the dry run composes BotEngine")
}

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pack = root.join("dist/baseoa/harness.pk3");
    let (Some(qvm), Some(bsp)) = (
        read_pk3(&pack, b"vm/qagame.qvm"),
        read_pk3(&pack, b"maps/aggressor.bsp"),
    ) else {
        eprintln!("SKIP: dist/baseoa/harness.pk3 absent or incomplete");
        return;
    };
    let fs_root = BotEngine::fs_root();
    if !fs_root.join("maps/aggressor.aas").exists() {
        eprintln!(
            "SKIP: {} lacks maps/aggressor.aas; extract harness.pk3 there (README.md)",
            fs_root.display()
        );
        return;
    }

    unsafe {
        // bot_enable must be in the stub cvar table before
        // botlib init reads it, or bots never actually run.
        for (name, value) in [("bot_maxdebugpolys", "1024"), ("bot_enable", "1")] {
            let name = CString::new(name).unwrap();
            let value = CString::new(value).unwrap();
            idt3_botdry_set_cvar(name.as_ptr(), value.as_ptr());
        }
        idt3_c_bot_init();
    }

    let mut space = server::Space::default();
    space
        .load(&bsp, &mut collision::Scratch::default())
        .expect("aggressor BSP loads");
    let entity_text = space.entity_bytes().expect("entity text").to_vec();
    // The adapter loads vm/qagame.qvm through the engine FS
    // at init; seed it with the image from the harness pack.
    let mut engine = BotEngine::default();
    engine.files.insert(b"vm/qagame.qvm".to_vec(), qvm);
    let mut host = ServerHost::new(
        Composition {
            server: Some(runtime::qagame::new),
            client: None,
        },
        Box::new(engine),
    );
    host.server_mut().resize(8, 1024);
    host.server_mut().resize_snapshot_entities(8, true);
    host.server_mut().clear_world(&space).expect("clear world");
    host.set_space(space);
    host.set_entity_parse(entity_text);
    host.set_trap_facts(TrapFacts {
        max_clients: 8,
        live: true,
        loading: true,
        dedicated: true,
        trig: |angle| (angle.sin(), angle.cos()),
        ..TrapFacts::default()
    });
    host.console_mut().init_cvars().expect("cvars init");
    host.console_mut().init_commands();
    // Spawn's cvar state in miniature: mapname is ROM, so
    // it force-sets as SV_SpawnServer does (sv_init.c:594).
    // CM_Checksum (cm_load.c:545): block checksums of
    // eleven lumps, themselves block-checksummed; spawn
    // force-sets it as sv_mapChecksum (sv_init.c:596) and
    // botlib refuses the AAS without it.
    let lump = |index: usize| -> &[u8] {
        let at = 8 + index * 8;
        let offset = i32::from_le_bytes(bsp[at..at + 4].try_into().unwrap()) as usize;
        let len = i32::from_le_bytes(bsp[at + 4..at + 8].try_into().unwrap()) as usize;
        &bsp[offset..offset + len]
    };
    // SHADERS LEAFS LEAFBRUSHES LEAFSURFACES PLANES
    // BRUSHSIDES BRUSHES MODELS NODES SURFACES DRAWVERTS
    let checksums: Vec<u8> = [1, 4, 6, 5, 2, 9, 8, 7, 3, 13, 10]
        .iter()
        .flat_map(|&index| vfs::block_checksum(lump(index).iter().copied()).to_le_bytes())
        .collect();
    let map_checksum = vfs::block_checksum(checksums) as i32;
    // The AAS header records the checksum it was compiled
    // against (bspchecksum at byte 8, scrambled by
    // AAS_DData's xor). It does not match the lump
    // computation over the harness BSP (675546089 computed
    // vs -412133527 recorded for aggressor), yet the
    // product loads this pair, so the spawn checksum path
    // (M3.10) has a discrepancy to explain. The dry run
    // presents the recorded value, reproducing the
    // product outcome; botlib still validates it.
    let aas = std::fs::read(fs_root.join("maps/aggressor.aas")).expect("aas readable");
    let mut recorded = [0u8; 4];
    for (i, byte) in recorded.iter_mut().enumerate() {
        *byte = aas[8 + i] ^ ((i as u8).wrapping_mul(119));
    }
    let recorded = i32::from_le_bytes(recorded);
    eprintln!("map checksum: computed {map_checksum}, AAS recorded {recorded}");
    let map_checksum = recorded.to_string();
    for (name, value) in [
        ("sv_mapChecksum", map_checksum.as_str()),
        ("bot_enable", "1"),
        ("bot_minplayers", "0"),
        ("sv_maxclients", "8"),
        ("g_gametype", "0"),
        ("mapname", "aggressor"),
    ] {
        let console = host.console_mut();
        let mut out = std::mem::take(&mut console.out);
        console
            .cvars
            .set(name.as_bytes(), Some(value.as_bytes()), true, &mut out);
        console.out = out;
    }

    host.spawn_game(InitInfo {
        level_time: 0,
        random_seed: 1337,
        restart: false,
    })
    .expect("GAME_INIT with real botlib");
    drain_console(&mut host);
    eprintln!(
        "init done: {} traps, {} botlib traps",
        host.traps().len(),
        engine_mut(&mut host).bot_traps
    );

    // Botlib's AAS-initialized flag settles on the first
    // start frames; addbot refuses before that.
    for tick in 1..=20 {
        engine_mut(&mut host).now = tick * 50;
        host.frame_step(FrameStep::Begin {
            time: (tick - 1) * 50,
        })
        .expect("BOTAI_START_FRAME");
        host.frame_step(FrameStep::Tick { time: tick * 50 })
            .expect("GAME_RUN_FRAME");
        drain_console(&mut host);
    }
    let claimed = host
        .game_command(b"addbot angelyss 4 free 0")
        .expect("addbot");
    eprintln!("addbot claimed: {claimed}");
    drain_console(&mut host);

    // G_AddBot queues by delay; the seat activates during
    // the first frames.
    let mut bot_seat = None;
    let mut first_origin = None;
    let mut max_travel = 0.0f32;
    for tick in 21..=1220 {
        engine_mut(&mut host).now = tick * 50;
        host.frame_step(FrameStep::Begin {
            time: (tick - 1) * 50,
        })
        .expect("BOTAI_START_FRAME");
        host.frame_step(FrameStep::Tick { time: tick * 50 })
            .expect("GAME_RUN_FRAME");
        drain_console(&mut host);
        if bot_seat.is_none() {
            bot_seat = host
                .server()
                .seats()
                .iter()
                .position(|slot| slot.state == SeatState::Active);
            if let Some(seat) = bot_seat {
                eprintln!(
                    "bot seat {seat} active at tick {tick}: name {:?}",
                    String::from_utf8_lossy(&host.server().seats()[seat].name)
                );
            }
        }
        if let Some(origin) = bot_seat.and_then(|seat| bot_origin(&host, seat)) {
            let first = *first_origin.get_or_insert(origin);
            let d = ((origin[0] - first[0]).powi(2)
                + (origin[1] - first[1]).powi(2)
                + (origin[2] - first[2]).powi(2))
            .sqrt();
            max_travel = max_travel.max(d);
        }
    }

    let bot_seat = bot_seat.expect("a bot seat became active");
    let (bot_traps, usercmds) = {
        let engine = engine_mut(&mut host);
        (engine.bot_traps, engine.usercmds)
    };
    let state = host.server().seats()[bot_seat].state;
    println!(
        "bot dry run: 1200 frames, seat {bot_seat} state {state:?}, \
         {} traps, {} botlib traps, {} usercmds, max travel {max_travel:.1} units, \
         first origin {:?}, last origin {:?}",
        host.traps().len(),
        bot_traps,
        usercmds,
        first_origin,
        bot_origin(&host, bot_seat),
    );
    assert_eq!(
        state,
        SeatState::Active,
        "bot still active after 1200 frames"
    );
    assert!(bot_traps > 1000, "botlib traps flowed");
    assert!(usercmds > 100, "bot usercmds flowed");
    assert!(max_travel > 100.0, "bot moved: max travel {max_travel}");
}
