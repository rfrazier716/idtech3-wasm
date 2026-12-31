//! Harness ledger taps in the raw composition (E5).
//!
//! The C taps (`engine/code/server/sv_harness.c`,
//! `sv_net_harness.c`, client ledger in `cl_retained.c`)
//! observed the match at existing boundaries and wrote
//! JSONL. This module is the same observer over the raw
//! composition boundaries: game traps, cgame traps,
//! usercmds, loopback packets, and the finished server
//! tick the runtime server host already builds
//! (`HarnessTick`). Line shapes, hash streams, fault
//! kinds, and cadence match the C ledger exactly, so the
//! corpus checks judge the raw artifact with the same
//! cases, faults, and negatives. Off unless the harness
//! cvars name it, exactly as C gated on `On()`.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use runtime::ClientCore;
use runtime::bots::dispatch::BotDispatch;
use runtime::engine::server::{HarnessTick, VmExport};
use runtime::guest::{GuestAccess, Trap};

use crate::instrument::{Drained, FileChunk, Guest, Instrument};
use crate::settings::Settings;
use crate::transcript::VmKind;

pub use crate::instrument::{NS_CLIENT, NS_SERVER};

const SNAP_TICKS: i32 = 20;
const MAX_HANDLES: i32 = 65;
const MAX_SFX_NAMES: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MatchFault {
    None,
    Goal,
    Entity,
    Usercmd,
    Packet,
}

#[derive(Clone, Copy, Default)]
struct Stream {
    count: i32,
    hash: u64,
}

pub fn harness_hash(mut h: u64, data: &[u8]) -> u64 {
    for &b in data {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    h
}

impl Stream {
    fn add(&mut self, data: &[u8]) {
        self.count += 1;
        self.hash = harness_hash(self.hash, data);
    }
    fn trap_add(&mut self, args: &[i32; 16], ret: i32) {
        let mut bytes = [0u8; 40];
        for (i, a) in args[..10].iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&a.to_le_bytes());
        }
        self.add(&bytes);
        self.hash = harness_hash(self.hash, &ret.to_le_bytes());
    }
    fn print(&mut self, out: &mut String, name: &str) {
        out.push_str(&format!(
            "\"{name}\":[{},\"{:016x}\"],",
            self.count, self.hash
        ));
        *self = Stream::default();
    }
}

/// Guest-memory hash, word-wise as C `HashGuest`.
pub fn hash_guest(data: &[u8]) -> u64 {
    if data.is_empty() {
        return 0;
    }
    let mut h = 0xcbf29ce484222325u64;
    for chunk in data.chunks_exact(4) {
        let w = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        h = (h ^ u64::from(w)).wrapping_mul(0x100000001b3);
        h ^= h >> 32;
    }
    h
}

fn f3(v: [f32; 3]) -> String {
    format!("[{:.3},{:.3},{:.3}]", v[0], v[1], v[2])
}

/// One match-ledger observer. `out` accumulates JSONL;
/// composition drains it to the harness file leg.
pub struct MatchLedger {
    pub checked: bool,
    pub on: bool,
    pub ticks: i32,
    pub tick: i32,
    pub fault: MatchFault,
    pub fault_tick: i32,
    pub out_path: String,
    pub out: String,
    pub console: Vec<String>,
    pub bot_rng: u32,
    game_traps: Stream,
    cgame_traps: Stream,
    packets: Stream,
    ref_entities: Stream,
    packet_bytes: i32,
    scenes: i32,
    view_org: [f32; 3],
    view_forward: [f32; 3],
    pub cgame_memory_hash: u64,
    sfx: Vec<String>,
    move_client: [i32; MAX_HANDLES as usize],
    move_key: [[i32; 4]; MAX_HANDLES as usize],
    weapon: [i32; MAX_HANDLES as usize],
    totals: [i32; 5],
    bots_in_play: Vec<usize>,
    pub done: bool,
}

impl Default for MatchFault {
    fn default() -> Self {
        MatchFault::None
    }
}

impl Default for MatchLedger {
    fn default() -> Self {
        Self {
            checked: false,
            on: false,
            ticks: 0,
            tick: 0,
            fault: MatchFault::None,
            fault_tick: 0,
            out_path: String::new(),
            out: String::new(),
            console: Vec::new(),
            bot_rng: 0,
            game_traps: Stream::default(),
            cgame_traps: Stream::default(),
            packets: Stream::default(),
            ref_entities: Stream::default(),
            packet_bytes: 0,
            scenes: 0,
            view_org: [0.0; 3],
            view_forward: [0.0; 3],
            cgame_memory_hash: 0,
            sfx: Vec::new(),
            move_client: [0; MAX_HANDLES as usize],
            move_key: [[0; 4]; MAX_HANDLES as usize],
            weapon: [0; MAX_HANDLES as usize],
            totals: [0; 5],
            bots_in_play: Vec::new(),
            done: false,
        }
    }
}

impl MatchLedger {
    /// C `On()` latch: first observer call reads the
    /// cvars. Composition supplies them.
    pub fn configure(&mut self, seed: i32, ticks: i32, fault: &str, fault_tick: i32, out: &str) {
        if self.checked {
            return;
        }
        self.checked = true;
        self.ticks = ticks;
        if ticks <= 0 {
            return;
        }
        self.on = true;
        self.fault_tick = fault_tick;
        self.fault = match fault {
            "goal" => MatchFault::Goal,
            "entity" => MatchFault::Entity,
            "usercmd" => MatchFault::Usercmd,
            "packet" => MatchFault::Packet,
            _ => MatchFault::None,
        };
        self.bot_rng = (seed as u32) ^ 0x626f7473;
        self.out_path = if out.is_empty() {
            String::from("/match.jsonl")
        } else {
            String::from(out)
        };
        self.sfx = alloc::vec![String::new(); MAX_SFX_NAMES];
        self.out.push_str(&format!(
            "{{\"t\":\"meta\",\"seed\":{seed},\"ticks\":{ticks}}}\n"
        ));
    }

    fn take_fault(&mut self, kind: MatchFault) -> bool {
        if self.fault != kind || self.tick < self.fault_tick {
            return false;
        }
        self.fault = MatchFault::None;
        self.console
            .push(format!("HARNESS_MATCH_FAULT tick={}", self.tick));
        true
    }

    /// Botlib random stream while the ledger is on.
    pub fn bot_rand(&mut self) -> i32 {
        self.bot_rng = self.bot_rng.wrapping_mul(1664525).wrapping_add(1013904223);
        ((self.bot_rng >> 16) & 0x7fff) as i32
    }

    pub fn usercmd(
        &mut self,
        seat: usize,
        cmd: &mut runtime::server::UserCmd,
        net: &mut NetHarness,
        loopback: bool,
    ) {
        if !self.on {
            return;
        }
        if self.fault == MatchFault::Usercmd
            && self.bots_in_play.contains(&seat)
            && self.take_fault(MatchFault::Usercmd)
        {
            cmd.angles[1] += 182;
        }
        net.usercmd(self.tick, loopback, cmd);
        self.totals[0] += 1;
        self.out.push_str(&format!(
            "{{\"t\":\"cmd\",\"c\":{seat},\"time\":{},\"angles\":[{},{},{}],\"move\":[{},{},{}],\"buttons\":{},\"weapon\":{}}}\n",
            cmd.server_time,
            cmd.angles[0],
            cmd.angles[1],
            cmd.angles[2],
            cmd.forward,
            cmd.right,
            cmd.up,
            cmd.buttons,
            cmd.weapon
        ));
    }

    /// Loopback packet as sent. False drops it (packet
    /// fault, server direction only, as C).
    pub fn packet(&mut self, sock: i32, data: &[u8]) -> bool {
        if !self.on {
            return true;
        }
        self.packets.add(&sock.to_le_bytes());
        self.packets.hash = harness_hash(self.packets.hash, data);
        self.packet_bytes += data.len() as i32;
        !(sock == NS_SERVER && self.take_fault(MatchFault::Packet))
    }

    fn goal_line(&mut self, kind: &str, handle: i32, g: &GoalRow) {
        self.totals[1] += 1;
        self.out.push_str(&format!(
            "{{\"t\":\"goal\",\"kind\":\"{kind}\",\"h\":{handle},\"area\":{},\"ent\":{},\"number\":{},\"flags\":{},\"origin\":{}}}\n",
            g.areanum,
            g.entitynum,
            g.number,
            g.flags,
            f3(g.origin)
        ));
    }

    /// Binder goal-line shape for Rust-owned handles:
    /// writes the line, answers the spoil gate.
    pub fn goal_line_rust(
        &mut self,
        nearby: bool,
        handle: i32,
        g: &GoalRow,
        candidate: bool,
    ) -> bool {
        if !self.on {
            return false;
        }
        self.goal_line(if nearby { "nearby" } else { "long" }, handle, g);
        candidate && self.take_fault(MatchFault::Goal)
    }

    fn observe_bot(&mut self, args: &[i32; 16], ret: i32, guest: &dyn GuestAccess) {
        let word = |addr: i32, off: u32| guest.word((addr as u32).wrapping_add(off));
        let float = |addr: i32, off: u32| guest.float((addr as u32).wrapping_add(off));
        match args[0] {
            546 => {
                self.out.push_str(&format!(
                    "{{\"t\":\"bot\",\"goalState\":{ret},\"client\":{}}}\n",
                    args[1]
                ));
            }
            557 => {
                if valid_handle(args[1]) {
                    // bot_initmove_t.client at +40.
                    self.move_client[args[1] as usize] = word(args[2], 40);
                }
            }
            527 => {
                let g = GoalRow::read(guest, args[2]);
                self.goal_line("push", args[1], &g);
            }
            549 => {
                if valid_handle(args[2]) {
                    // bot_moveresult_t: failure 0, blocked 8,
                    // traveltype 16, movedir 28.
                    let key = [
                        word(args[3], 12),
                        word(args[1], 16),
                        word(args[1], 0),
                        word(args[1], 8),
                    ];
                    if key != self.move_key[args[2] as usize] {
                        self.move_key[args[2] as usize] = key;
                        self.totals[2] += 1;
                        let dir = [float(args[1], 28), float(args[1], 32), float(args[1], 36)];
                        self.out.push_str(&format!(
                            "{{\"t\":\"move\",\"client\":{},\"goalArea\":{},\"travel\":{},\"failure\":{},\"blocked\":{},\"dir\":{}}}\n",
                            self.move_client[args[2] as usize],
                            key[0],
                            key[1],
                            key[2],
                            key[3],
                            f3(dir)
                        ));
                    }
                }
            }
            558 => {
                if valid_handle(args[1]) && self.weapon[args[1] as usize] != ret {
                    self.weapon[args[1] as usize] = ret;
                    self.totals[3] += 1;
                    self.out.push_str(&format!(
                        "{{\"t\":\"weapon\",\"h\":{},\"weapon\":{ret}}}\n",
                        args[1]
                    ));
                }
            }
            _ => {}
        }
    }

    /// Game trap observer; returns spoil handle gate via
    /// caller (goal line leg), as the binder split it.
    pub fn game_trap(&mut self, trap: &Trap, ret: i32, guest: &dyn GuestAccess) {
        if !self.on {
            return;
        }
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        self.game_traps.trap_add(&args, ret);
        self.observe_bot(&args, ret, guest);
    }

    /// Cgame trap observer (after dispatch, with ret).
    pub fn cgame_trap(
        &mut self,
        trap: &Trap,
        ret: i32,
        guest: &dyn GuestAccess,
        net: &mut NetHarness,
    ) {
        if !self.on {
            return;
        }
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        self.cgame_traps.trap_add(&args, ret);
        match trap.number {
            0 => {
                let text = guest.string(trap.arg(1) as u32);
                net.print(&String::from_utf8_lossy(&text));
            }
            34 => {
                if ret > 0 && (ret as usize) < MAX_SFX_NAMES {
                    let name = guest.string(trap.arg(1) as u32);
                    self.sfx[ret as usize] = String::from_utf8_lossy(&name).into_owned();
                }
            }
            28 | 29 => {
                let local = trap.number == 29;
                let handle = if local { trap.arg(1) } else { trap.arg(4) };
                self.totals[4] += 1;
                let file = if handle > 0 && (handle as usize) < MAX_SFX_NAMES {
                    self.sfx[handle as usize].as_str()
                } else {
                    ""
                };
                self.out.push_str(&format!(
                    "{{\"t\":\"sound\",\"ent\":{},\"channel\":{},\"file\":\"{file}\"}}\n",
                    if local { -1 } else { trap.arg(2) },
                    if local { trap.arg(2) } else { trap.arg(3) }
                ));
            }
            41 => {
                // refEntity_t is 140 bytes in the guest image
                // (tr_types.h; tr_rust.c static assert).
                let mut bytes = [0u8; 140];
                guest.bytes(trap.arg(1) as u32, &mut bytes);
                self.ref_entities.add(&bytes);
            }
            44 => {
                // refdef_t: rdflags +0? vieworg/viewaxis
                // offsets from tr_types.h via guests scene.
                let base = trap.arg(1) as u32;
                let rdflags = guest.word(base.wrapping_add(REFDEF_RDFLAGS));
                if rdflags & 1 == 0 {
                    self.scenes += 1;
                    self.view_org = [
                        guest.float(base.wrapping_add(REFDEF_VIEWORG)),
                        guest.float(base.wrapping_add(REFDEF_VIEWORG + 4)),
                        guest.float(base.wrapping_add(REFDEF_VIEWORG + 8)),
                    ];
                    self.view_forward = [
                        guest.float(base.wrapping_add(REFDEF_VIEWAXIS)),
                        guest.float(base.wrapping_add(REFDEF_VIEWAXIS + 4)),
                        guest.float(base.wrapping_add(REFDEF_VIEWAXIS + 8)),
                    ];
                }
            }
            _ => {}
        }
    }

    pub fn entity_fault(&mut self, bots_in_play: &[usize]) -> Option<usize> {
        self.bots_in_play = bots_in_play.to_vec();
        if !self.on || bots_in_play.is_empty() {
            return None;
        }
        if self.fault == MatchFault::Entity && self.tick + 1 >= self.fault_tick {
            self.fault = MatchFault::None;
            self.console
                .push(format!("HARNESS_MATCH_FAULT tick={}", self.tick + 1));
            return Some(bots_in_play[0]);
        }
        None
    }

    /// Finished server tick: net line first, then tick,
    /// snapshot every 20, summary at the end. Returns
    /// the net fault (code, value) for the host to apply.
    pub fn tick(
        &mut self,
        tick: &HarnessTick,
        net: &mut NetHarness,
        client: Option<&ClientNetState>,
    ) -> (i32, i32) {
        if !self.on {
            return (0, 0);
        }
        self.tick += 1;
        let fault = net.tick_line(&mut self.out, self.tick, tick, client);
        let mut line = format!(
            "{{\"t\":\"tick\",\"tick\":{},\"time\":{},\"players\":\"{:016x}\",\"entities\":\"{:016x}\",",
            self.tick, tick.time, tick.players_hash, tick.entities_hash
        );
        self.game_traps.print(&mut line, "gameTraps");
        self.cgame_traps.print(&mut line, "cgameTraps");
        self.packets.print(&mut line, "packets");
        self.ref_entities.print(&mut line, "refEntities");
        line.push_str(&format!(
            "\"packetBytes\":{},\"botRng\":{},\"scenes\":{},\"viewOrg\":{},\"viewForward\":[{:.4},{:.4},{:.4}]}}\n",
            self.packet_bytes,
            self.bot_rng,
            self.scenes,
            f3(self.view_org),
            self.view_forward[0],
            self.view_forward[1],
            self.view_forward[2]
        ));
        self.out.push_str(&line);
        self.packet_bytes = 0;
        self.scenes = 0;
        if self.tick % SNAP_TICKS == 0 {
            self.snapshot_rows(tick);
        }
        if self.tick >= self.ticks {
            self.out.push_str(&format!(
                "{{\"t\":\"summary\",\"ticks\":{},\"cmds\":{},\"goals\":{},\"moves\":{},\"weapons\":{},\"sounds\":{}}}\n",
                self.tick, self.totals[0], self.totals[1], self.totals[2], self.totals[3],
                self.totals[4]
            ));
            self.on = false;
            self.done = true;
            net.finish();
            self.console
                .push(format!("HARNESS_MATCH_DONE ticks={}", self.tick));
        }
        fault
    }

    fn snapshot_rows(&mut self, tick: &HarnessTick) {
        let mut s = format!(
            "{{\"t\":\"snap\",\"tick\":{},\"time\":{},\"gameMemory\":\"{:016x}\",\"cgameMemory\":\"{:016x}\",\"players\":[",
            self.tick, tick.time, tick.game_memory_hash, self.cgame_memory_hash
        );
        for (i, p) in tick.players.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"c\":{},\"bot\":{},\"state\":{},\"ping\":{},\"origin\":{},\"velocity\":{},\"angles\":{},\"pmType\":{},\"pmFlags\":{},\"ground\":{},\"weapon\":{},\"weaponState\":{},\"eFlags\":{},",
                p.seat,
                i32::from(p.bot),
                p.state,
                p.ping,
                f3(p.origin),
                f3(p.velocity),
                f3(p.angles),
                p.pm_type,
                p.pm_flags,
                p.ground_entity,
                p.weapon,
                p.weapon_state,
                p.e_flags
            ));
            for (name, row) in [
                ("stats", &p.stats),
                ("persistant", &p.persistant),
                ("ammo", &p.ammo),
                ("powerups", &p.powerups),
            ] {
                s.push_str(&format!("\"{name}\":["));
                for (j, v) in row.iter().enumerate() {
                    if j > 0 {
                        s.push(',');
                    }
                    s.push_str(&format!("{v}"));
                }
                s.push_str("],");
            }
            s.pop();
            s.push('}');
        }
        s.push_str("],\"entities\":[");
        for (i, e) in tick.entities.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"id\":{},\"eType\":{},\"eFlags\":{},\"origin\":{},\"trType\":{},\"trTime\":{},\"trBase\":{},\"trDelta\":{},\"other\":{},\"model\":{},\"event\":{},\"weapon\":{},\"powerups\":{},\"svFlags\":{},\"contents\":{},\"owner\":{}}}",
                e.id,
                e.e_type,
                e.e_flags,
                f3(e.origin),
                e.tr_type,
                e.tr_time,
                f3(e.tr_base),
                f3(e.tr_delta),
                e.other_entity,
                e.model_index,
                e.event,
                e.weapon,
                e.powerups,
                e.sv_flags,
                e.contents,
                e.owner
            ));
        }
        s.push_str("]}\n");
        self.out.push_str(&s);
    }
}

fn valid_handle(h: i32) -> bool {
    h > 0 && h < MAX_HANDLES
}

pub struct GoalRow {
    pub origin: [f32; 3],
    pub areanum: i32,
    pub entitynum: i32,
    pub number: i32,
    pub flags: i32,
}

impl GoalRow {
    /// bot_goal_t guest layout: origin 0, areanum 12,
    /// mins 16, maxs 28, entitynum 40, number 44,
    /// flags 48.
    pub fn read(guest: &dyn GuestAccess, addr: i32) -> Self {
        let base = addr as u32;
        Self {
            origin: [
                guest.float(base),
                guest.float(base.wrapping_add(4)),
                guest.float(base.wrapping_add(8)),
            ],
            areanum: guest.word(base.wrapping_add(12)),
            entitynum: guest.word(base.wrapping_add(40)),
            number: guest.word(base.wrapping_add(44)),
            flags: guest.word(base.wrapping_add(48)),
        }
    }
}

// refdef_t offsets, filled from tr_types.h check below.
pub const REFDEF_RDFLAGS: u32 = 76;
pub const REFDEF_VIEWORG: u32 = 24;
pub const REFDEF_VIEWAXIS: u32 = 36;

/// Client net state for the net ledger line, the
/// `Harness_NetClientState` projection.
#[derive(Clone, Default)]
pub struct ClientNetState {
    pub state: i32,
    pub incoming_seq: i32,
    pub server_cmd_seq: i32,
    pub reliable_seq: i32,
    pub reliable_ack: i32,
    pub snap_valid: bool,
    pub snap_time: i32,
    pub snap_number: i32,
    pub num_entities: i32,
    pub entities_hash: u64,
    pub strings_hash: u64,
    pub ps_origin: [f32; 3],
    pub ps_velocity: [f32; 3],
    pub ps_angles: [f32; 3],
    pub ps_command_time: i32,
    pub ps_pm_type: i32,
    pub ps_ground: i32,
    pub ps_weapon: i32,
    pub ps_viewheight: i32,
    pub ps_stats: [i32; 16],
    pub ps_persistant: [i32; 16],
    pub ps_ammo: [i32; 16],
    pub ps_powerups: [i32; 16],
}

/// Network-schedule impairment + net ledger lines.
/// Port of sv_net_harness.c; composition supplies the
/// virtual clock and packet legs.
#[derive(Default)]
pub struct NetHarness {
    pub checked: bool,
    pub on: bool,
    seed: u32,
    from: i32,
    until: i32,
    drop: i32,
    duplicate: i32,
    reorder: i32,
    latency: i32,
    jitter: i32,
    fault: NetFault,
    pub dirs: [NetDir; 2],
    misses: i32,
    worst_miss: f32,
    pub finished: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum NetFault {
    #[default]
    None,
    Noop,
    Clock,
    Old,
    Delta,
    Reliable,
    Predict,
}

#[derive(Default, Clone)]
pub struct NetDir {
    rng: u32,
    pub sent: i32,
    dropped: i32,
    delayed: i32,
    duplicated: i32,
    arrived: i32,
    late: i32,
    copies: i32,
    most: i32,
    overflow: i32,
    fragments: i32,
    newest: i32,
    pub held: Vec<HeldPacket>,
}

#[derive(Clone)]
pub struct HeldPacket {
    pub release_ms: i32,
    pub n: i32,
    pub copy: bool,
    pub data: Vec<u8>,
}

impl NetDir {
    fn draw(&mut self, n: u32) -> u32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        ((u64::from(self.rng) * u64::from(n)) >> 32) as u32
    }
    fn totals(&self) -> String {
        format!(
            "{{\"sent\":{},\"dropped\":{},\"delayed\":{},\"duplicated\":{},\"arrived\":{},\"late\":{},\"copies\":{},\"held\":{},\"most\":{},\"overflow\":{},\"fragments\":{}}}",
            self.sent,
            self.dropped,
            self.delayed,
            self.duplicated,
            self.arrived,
            self.late,
            self.copies,
            self.held.len(),
            self.most,
            self.overflow,
            self.fragments
        )
    }
}

impl NetHarness {
    /// Latch on first loopback send, as C. `clock_seed`
    /// is the wall seed for the clock fault.
    pub fn configure(
        &mut self,
        spec: &str,
        match_ticks: i32,
        clock_seed: u32,
        vclock_active: bool,
    ) -> Result<(), String> {
        if self.checked {
            return Ok(());
        }
        self.checked = true;
        if spec.is_empty() || match_ticks <= 0 {
            return Ok(());
        }
        let parts: Vec<&str> = spec.split_whitespace().collect();
        if parts.len() != 9 {
            return Err(format!("harness_net: bad schedule '{spec}'"));
        }
        let num = |i: usize| parts[i].parse::<i32>().unwrap_or(0);
        self.seed = num(0) as u32;
        self.from = num(1);
        self.until = num(2);
        self.drop = num(3);
        self.duplicate = num(4);
        self.reorder = num(5);
        self.latency = num(6);
        self.jitter = num(7);
        self.fault = match parts[8] {
            "none" => NetFault::None,
            "noop" => NetFault::Noop,
            "clock" => NetFault::Clock,
            "old" => NetFault::Old,
            "delta" => NetFault::Delta,
            "reliable" => NetFault::Reliable,
            "predict" => NetFault::Predict,
            other => return Err(format!("harness_net: no fault '{other}'")),
        };
        if !vclock_active {
            return Err(String::from(
                "harness_net needs the virtual clock (harness_seed)",
            ));
        }
        if self.latency < 0
            || self.jitter < 0
            || !(0..=1000).contains(&self.drop)
            || !(0..=1000).contains(&self.reorder)
            || !(0..=1000).contains(&self.duplicate)
            || self.latency + self.jitter + 2 > 12
        {
            return Err(String::from("harness_net: schedule out of range"));
        }
        if self.fault == NetFault::Clock {
            self.seed ^= clock_seed;
        }
        self.dirs[0].rng = self.seed ^ 0x636c6e74;
        self.dirs[1].rng = self.seed ^ 0x73727672;
        self.on = true;
        Ok(())
    }

    pub fn print(&mut self, text: &str) {
        if let Some(at) = text.find("Prediction miss: ") {
            let rest = &text[at + 16..];
            if let Ok(v) = rest.trim().parse::<f32>() {
                self.misses += 1;
                if v > self.worst_miss {
                    self.worst_miss = v;
                }
            }
        }
    }

    pub fn usercmd(&mut self, tick: i32, loopback: bool, cmd: &mut runtime::server::UserCmd) {
        if self.on && self.fault == NetFault::Predict && loopback && tick >= self.until {
            // Server turns and drives the player during
            // settle. Forward is part of the fault: scripted
            // movement is exhausted by settle, so yaw alone
            // rotates a stationary player and cannot create
            // the prediction miss this fault must prove.
            cmd.angles[1] += 1820;
            cmd.forward = 127;
        }
    }

    /// Send leg. Returns true when held (caller must not
    /// deliver directly). `now_ms`/`step_ms` virtual clock.
    pub fn send(
        &mut self,
        out: &mut String,
        tick: i32,
        sock: i32,
        data: &[u8],
        net_off: bool,
        now_ms: i32,
        step_ms: i32,
    ) -> bool {
        if !self.on {
            return false;
        }
        let dir = &mut self.dirs[sock as usize];
        dir.sent += 1;
        let n = dir.sent;
        if data.len() >= 4 {
            let seq = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            if seq != u32::MAX && seq & 0x8000_0000 != 0 {
                dir.fragments += 1;
            }
        }
        if tick < self.from || tick >= self.until || self.fault == NetFault::Noop || net_off {
            dir.newest = n;
            return false;
        }
        let drop = dir.draw(1000) < self.drop as u32;
        let dup = dir.draw(1000) < self.duplicate as u32;
        let reorder = dir.draw(1000) < self.reorder as u32;
        let jit = dir.draw(self.jitter as u32 + 1) as i32;
        let copy_jit = dir.draw(self.jitter as u32 + 1) as i32;
        let delay = self.latency + if reorder { 2 } else { 0 } + jit;
        let copy_delay = self.latency + copy_jit;
        let extra = if sock == NS_CLIENT { 1 } else { 0 };
        let mut copy_held = -1;
        if !drop {
            Self::hold(dir, now_ms + (delay + extra) * step_ms, n, false, data);
            dir.delayed += i32::from(delay > 0);
            if dup {
                copy_held = copy_delay;
                Self::hold(dir, now_ms + (copy_delay + extra) * step_ms, n, true, data);
                dir.duplicated += 1;
            }
        } else {
            dir.dropped += 1;
        }
        out.push_str(&format!(
            "{{\"t\":\"pkt\",\"from\":\"{}\",\"n\":{n},\"delay\":{},\"copy\":{copy_held}}}\n",
            if sock == NS_CLIENT {
                "client"
            } else {
                "server"
            },
            if drop { -1 } else { delay }
        ));
        true
    }

    fn hold(dir: &mut NetDir, release_ms: i32, n: i32, copy: bool, data: &[u8]) {
        if dir.held.len() >= 64 || data.len() > 1400 {
            dir.overflow += 1;
            return;
        }
        dir.held.push(HeldPacket {
            release_ms,
            n,
            copy,
            data: data.to_vec(),
        });
        if dir.held.len() as i32 > dir.most {
            dir.most = dir.held.len() as i32;
        }
    }

    /// Receive leg: one due held packet for reader `sock`
    /// (opposite direction queue), earliest release then
    /// lowest n. C NET_GetLoopPacket checks the held queue
    /// before the bypass queue on every call, so delivery
    /// interleaves held and bypass packets one at a time.
    pub fn receive_one(&mut self, sock: i32, now_ms: i32) -> Option<HeldPacket> {
        if !self.on {
            return None;
        }
        let from = 1 - sock as usize;
        let dir = &mut self.dirs[from];
        let mut best: Option<usize> = None;
        for (i, p) in dir.held.iter().enumerate() {
            if p.release_ms <= now_ms {
                let better = match best {
                    None => true,
                    Some(b) => (p.release_ms, p.n) < (dir.held[b].release_ms, dir.held[b].n),
                };
                if better {
                    best = Some(i);
                }
            }
        }
        let i = best?;
        let p = dir.held.remove(i);
        dir.arrived += 1;
        if p.copy {
            dir.copies += 1;
        } else if p.n < dir.newest {
            dir.late += 1;
        }
        if p.n > dir.newest {
            dir.newest = p.n;
        }
        Some(p)
    }

    /// Receive leg: due held packets for reader `sock`,
    /// in delivery order.
    pub fn receive(&mut self, sock: i32, now_ms: i32) -> Vec<HeldPacket> {
        let mut due = Vec::new();
        while let Some(p) = self.receive_one(sock, now_ms) {
            due.push(p);
        }
        due
    }

    pub fn fault(&self) -> NetFault {
        self.fault
    }

    fn finish(&mut self) {
        self.finished = true;
    }

    /// Net line + delta/reliable fault verdict.
    pub fn tick_line(
        &mut self,
        out: &mut String,
        tick: i32,
        t: &HarnessTick,
        client: Option<&ClientNetState>,
    ) -> (i32, i32) {
        if !self.on || self.finished {
            return (0, 0);
        }
        let server_state = if t.net.present { t.net.state } else { 0 };
        let client_state = client.map(|c| c.state).unwrap_or(0);
        let mut s = format!(
            "{{\"t\":\"net\",\"tick\":{tick},\"time\":{},\"state\":[{server_state},{client_state}]",
            t.time
        );
        let player = t
            .players
            .iter()
            .find(|p| t.net.present && p.seat == t.net.seat);
        if let (Some(c), Some(p)) = (client, player) {
            if t.net.state == 4 && c.snap_valid {
                let slot = (c.snap_number & 31) as usize;
                s.push_str(&format!(
                    ",\"server\":{},\"client\":{},\"snapTime\":{},\"snapNumber\":{},\"entitiesSent\":[{},\"{:016x}\"],\"entitiesGot\":[{},\"{:016x}\"],\"serverStrings\":\"{:016x}\",\"clientStrings\":\"{:016x}\",\"accepted\":[{},{}],\"serverCommands\":[{},{},{}],\"clientCommands\":[{},{},{}]",
                    player_row(
                        p.origin, p.velocity, p.angles, p.command_time, p.pm_type,
                        p.ground_entity, p.weapon, p.viewheight, &p.stats, &p.persistant,
                        &p.ammo, &p.powerups
                    ),
                    player_row(
                        c.ps_origin, c.ps_velocity, c.ps_angles, c.ps_command_time,
                        c.ps_pm_type, c.ps_ground, c.ps_weapon, c.ps_viewheight, &c.ps_stats,
                        &c.ps_persistant, &c.ps_ammo, &c.ps_powerups
                    ),
                    c.snap_time,
                    c.snap_number,
                    t.net.frame_counts[slot],
                    t.net.frame_hashes[slot],
                    c.num_entities,
                    c.entities_hash,
                    t.net.strings_hash,
                    c.strings_hash,
                    t.net.incoming_sequence,
                    c.incoming_seq,
                    t.net.reliable_sequence,
                    c.server_cmd_seq,
                    t.net.reliable_acknowledge,
                    c.reliable_seq,
                    t.net.last_client_command,
                    c.reliable_ack
                ));
            }
        }
        s.push_str(&format!(
            ",\"misses\":{},\"worstMiss\":{:.3},\"fromClient\":{},\"fromServer\":{}}}\n",
            self.misses,
            self.worst_miss,
            self.dirs[0].totals(),
            self.dirs[1].totals()
        ));
        self.misses = 0;
        self.worst_miss = 0.0;
        out.push_str(&s);
        // Delta/reliable faults, tick >= from, active seat.
        if tick >= self.from && t.net.present && t.net.state == 4 {
            match self.fault {
                NetFault::Delta => return (1, t.net.outgoing_sequence - 1),
                NetFault::Reliable => return (2, 0),
                _ => {}
            }
        }
        (0, 0)
    }
}

#[allow(clippy::too_many_arguments)]
fn player_row(
    origin: [f32; 3],
    velocity: [f32; 3],
    angles: [f32; 3],
    command_time: i32,
    pm_type: i32,
    ground: i32,
    weapon: i32,
    viewheight: i32,
    stats: &[i32; 16],
    persistant: &[i32; 16],
    ammo: &[i32; 16],
    powerups: &[i32; 16],
) -> String {
    let row = |r: &[i32; 16]| {
        let mut s = String::from("[");
        for (i, v) in r.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!("{v}"));
        }
        s.push(']');
        s
    };
    format!(
        "{{\"origin\":{},\"velocity\":{},\"angles\":{},\"commandTime\":{command_time},\"pmType\":{pm_type},\"ground\":{ground},\"weapon\":{weapon},\"viewheight\":{viewheight},\"stats\":{},\"persistant\":{},\"ammo\":{},\"powerups\":{}}}",
        f3(origin),
        f3(velocity),
        f3(angles),
        row(stats),
        row(persistant),
        row(ammo),
        row(powerups)
    )
}

/// Demo ledger (HARNESS_LEDGER): sound events and state
/// samples every 30 rendered demo frames.
#[derive(Default)]
pub struct DemoLedger {
    pub on: bool,
    pub frame: i32,
    pub lines: Vec<String>,
    sfx: Vec<String>,
}

impl DemoLedger {
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        if on && self.sfx.is_empty() {
            self.sfx = alloc::vec![String::new(); 2048];
        }
    }
    pub fn reset_frame(&mut self) {
        self.frame = 0;
    }
    fn sfx_name(&self, handle: i32) -> &str {
        if handle < 0 || handle as usize >= self.sfx.len() {
            return "";
        }
        &self.sfx[handle as usize]
    }
    pub fn register_sound(&mut self, handle: i32, name: &str) {
        if handle >= 0 && (handle as usize) < self.sfx.len() {
            self.sfx[handle as usize] = String::from(name);
        }
    }
    pub fn sound(&mut self, kind: &str, ent: i32, channel: i32, file: &str, server_time: i32) {
        if !self.on {
            return;
        }
        self.lines.push(format!(
            "HARNESS_LEDGER {{\"type\":\"sound\",\"kind\":\"{kind}\",\"frame\":{},\"serverTime\":{server_time},\"ent\":{ent},\"channel\":{channel},\"file\":\"{file}\"}}",
            self.frame
        ));
    }
    pub fn sound_handle(
        &mut self,
        kind: &str,
        ent: i32,
        channel: i32,
        handle: i32,
        server_time: i32,
    ) {
        let file = String::from(self.sfx_name(handle));
        self.sound(kind, ent, channel, &file, server_time);
    }
    pub fn state_sample(&mut self, server_time: i32, snap: &DemoSnap) {
        let mut s = format!(
            "HARNESS_LEDGER {{\"type\":\"state\",\"frame\":{},\"serverTime\":{server_time},\"snapServerTime\":{},\"player\":{{\"clientNum\":{},\"origin\":{},\"velocity\":{},\"viewangles\":{},\"health\":{},\"armor\":{},\"weapon\":{},\"team\":{},\"score\":{},\"pm_type\":{}}},\"entities\":[",
            self.frame,
            snap.snap_time,
            snap.client_num,
            f3(snap.origin),
            f3(snap.velocity),
            f3(snap.viewangles),
            snap.health,
            snap.armor,
            snap.weapon,
            snap.team,
            snap.score,
            snap.pm_type
        );
        for (i, e) in snap.entities.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"id\":{},\"eType\":{},\"clientNum\":{},\"origin\":{},\"trajBase\":{},\"trajDelta\":{},\"trType\":{},\"weapon\":{},\"modelindex\":{},\"event\":{}}}",
                e.id,
                e.e_type,
                e.client_num,
                f3(e.origin),
                f3(e.traj_base),
                f3(e.traj_delta),
                e.tr_type,
                e.weapon,
                e.model_index,
                e.event
            ));
        }
        s.push_str("]}");
        self.lines.push(s);
    }
}

#[derive(Default)]
pub struct DemoSnap {
    pub snap_time: i32,
    pub client_num: i32,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub viewangles: [f32; 3],
    pub health: i32,
    pub armor: i32,
    pub weapon: i32,
    pub team: i32,
    pub score: i32,
    pub pm_type: i32,
    pub entities: Vec<DemoEntity>,
}

#[derive(Default)]
pub struct DemoEntity {
    pub id: i32,
    pub e_type: i32,
    pub client_num: i32,
    pub origin: [f32; 3],
    pub traj_base: [f32; 3],
    pub traj_delta: [f32; 3],
    pub tr_type: i32,
    pub weapon: i32,
    pub model_index: i32,
    pub event: i32,
}

#[derive(Default)]
pub struct Harness {
    pub match_ledger: MatchLedger,
    pub net: NetHarness,
    pub demo: DemoLedger,
    /// Snap cgameMemory hash, computed at cgame call
    /// exit. Cloning guest memory per trap dominated
    /// raw match wall time.
    pub cgame_memory_hash: u64,
    pub cgame_memory_valid: bool,
    pub client_net: Option<ClientNetState>,
    /// Virtual clock (common.c precedence).
    pub vclock_active: bool,
    pub vclock_ms: i32,
    pub vclock_step: i32,
    /// Transcript recorder (vm_transcript.c port).
    pub transcript: crate::transcript::Transcript,
    pub cgame_depth: usize,
    pub ui_depth: usize,
    pub demo_server_time: i32,
    pub match_file_written: usize,
    pub transcript_file_written: usize,
    /// UI cursor as drawn, for the probe: the handle the UI
    /// registered for its cursor shader, and the screen
    /// pixel centre of the last stretch-pic drawn with it.
    pub ui_cursor_shader: Option<i32>,
    pub ui_cursor: Option<(f32, f32)>,
}

/// q3_ui cursor shader (ui_qmenu.c Menu_Cache), drawn
/// every UI refresh at uis.cursorx/y (ui_atoms.c).
const UI_CURSOR_SHADER: &[u8] = b"menu/art/3_cursor2";
/// UI traps (ui_public.h): R_REGISTERSHADERNOMIP, R_DRAWSTRETCHPIC.
const UI_REGISTER_SHADER_NOMIP: i32 = 20;
const UI_DRAW_STRETCH_PIC: i32 = 27;

/// NUL-terminated string at a QVM data address.
fn guest_str(memory: &[u8], address: i32) -> &[u8] {
    let start = (address as u32 as usize).min(memory.len());
    let rest = &memory[start..];
    &rest[..rest.iter().position(|&b| b == 0).unwrap_or(rest.len())]
}

fn vm_kind(guest: Guest) -> VmKind {
    match guest {
        Guest::Game => VmKind::Game,
        Guest::Cgame => VmKind::Cgame,
        Guest::Ui => VmKind::Ui,
    }
}

fn trap_args(trap: &Trap) -> [i32; 16] {
    let mut args = [0i32; 16];
    args[0] = trap.number;
    args[1..].copy_from_slice(&trap.args);
    args
}

impl Instrument for Harness {
    const ON: bool = true;

    fn setting(&mut self, name: &str, value: &str) {
        if name == "harness_ledger" {
            self.demo.set_on(value != "0");
        }
    }

    fn configure(&mut self, settings: &Settings) {
        let seed: i32 = settings.parse("harness_seed").unwrap_or(0);
        let fixed: i32 = settings.parse("fixedtime").unwrap_or(0);
        let transcript_step: i32 = settings.parse("harness_transcript_vclock").unwrap_or(0);
        // Presence, not value, selects harness_vclock: a set
        // "0" turns the clock off even with a seed.
        let step = if settings.contains("harness_vclock") {
            settings.parse("harness_vclock").unwrap_or(0)
        } else if transcript_step > 0 {
            transcript_step
        } else if seed != 0 {
            if fixed > 0 { fixed } else { 50 }
        } else {
            0
        };
        self.vclock_step = step;
        self.vclock_active = step > 0;
        self.vclock_ms = if settings.contains("harness_seed") {
            1000 + seed.rem_euclid(60000)
        } else {
            1000
        };
        self.transcript.vclock_step = step;
        let target = settings.get("harness_transcript").unwrap_or_default();
        let out = settings.get("harness_transcript_out").unwrap_or_default();
        let debug = settings.flag("harness_transcript_debug").unwrap_or(false);
        let fault_trap: i32 = settings
            .parse("harness_transcript_fault_trap")
            .unwrap_or(-1);
        self.transcript.configure(target, out, debug, fault_trap);
        if let Some(on) = settings.flag("harness_ledger") {
            self.demo.set_on(on);
        }
    }

    fn configure_match(&mut self, settings: &Settings) {
        if self.match_ledger.checked {
            return;
        }
        let seed: i32 = settings.parse("harness_seed").unwrap_or(0);
        let ticks: i32 = settings.parse("harness_match").unwrap_or(0);
        let fault = settings.get("harness_match_fault").unwrap_or_default();
        let fault_tick: i32 = settings.parse("harness_match_fault_tick").unwrap_or(0);
        let out = settings.get("harness_match_out").unwrap_or_default();
        self.match_ledger
            .configure(seed, ticks, fault, fault_tick, out);
    }

    fn configure_net(&mut self, settings: &Settings, real_now_ms: u32) -> Option<String> {
        if self.net.checked {
            return None;
        }
        let spec = settings.get("harness_net").unwrap_or_default();
        let ticks = self.match_ledger.ticks;
        let active = self.vclock_active;
        // Clock fault wall seed: C reads gettimeofday in
        // Configure, not the engine rand stream. Drawing
        // host rand here shifted every later seeded leg in
        // ordinary matches with no harness_net schedule.
        let clock_seed =
            (real_now_ms / 1000).wrapping_mul(1_000_000) ^ ((real_now_ms % 1000) * 1000);
        self.net
            .configure(spec, ticks, clock_seed, active)
            .err()
            .map(|e| format!("ERROR: {e}"))
    }

    fn clock_active(&self) -> bool {
        self.vclock_active
    }

    fn clock(&mut self, advance: bool) -> Option<i32> {
        if !self.vclock_active {
            return None;
        }
        if advance {
            self.vclock_ms = self.vclock_ms.wrapping_add(self.vclock_step);
        }
        Some(self.vclock_ms)
    }

    fn loopback_send(&mut self, settings: &Settings, sock: i32, packet: &[u8], now: i32) -> bool {
        if !self.match_ledger.packet(sock, packet) {
            return false;
        }
        let tick = self.match_ledger.tick;
        let net_off = settings.flag("harness_net_off").unwrap_or(false);
        let step = if self.vclock_step > 0 {
            self.vclock_step
        } else {
            50
        };
        let held = self.net.send(
            &mut self.match_ledger.out,
            tick,
            sock,
            packet,
            net_off,
            now,
            step,
        );
        !held
    }

    fn loopback_due(&mut self, sock: i32, now: i32) -> Option<Vec<u8>> {
        self.net.receive_one(sock, now).map(|held| held.data)
    }

    fn rewinds_held_sequence(&self) -> bool {
        self.net.fault() == NetFault::Old
    }

    fn observe_client(&mut self, core: &ClientCore) {
        // connstate_t: uninitialized 0, disconnected 1,
        // authorizing 2, connecting 3, challenging 4,
        // connected 5, loading 6, primed 7, active 8,
        // cinematic 9 (q_shared.h).
        let state = match core.state {
            runtime::client::SessionState::Disconnected => 1,
            runtime::client::SessionState::Connecting => 3,
            runtime::client::SessionState::Challenging => 4,
            runtime::client::SessionState::Connected => 5,
            runtime::client::SessionState::Loading => 6,
            runtime::client::SessionState::Primed => 7,
            runtime::client::SessionState::Active => 8,
            runtime::client::SessionState::Demo => 9,
        };
        let mut entities_hash = 0u64;
        for e in &core.snap.entities {
            for w in e {
                entities_hash = harness_hash(entities_hash, &w.as_i32().to_le_bytes());
            }
        }
        let mut strings_hash = 0u64;
        if core.state == runtime::client::SessionState::Active && core.snap.summary.valid {
            for i in 0..1024 {
                if let Some(cs) = core.configstrings.get(i) {
                    strings_hash = harness_hash(strings_hash, cs);
                }
                strings_hash = harness_hash(strings_hash, &[0]);
            }
        }
        let p = &core.snap.player;
        let word = |i: usize| p[i].as_i32();
        let float = |i: usize| p[i].as_f32();
        let row = |base: usize| {
            let mut r = [0i32; 16];
            for (j, v) in r.iter_mut().enumerate() {
                *v = word(base + j);
            }
            r
        };
        self.client_net = Some(ClientNetState {
            state,
            incoming_seq: core.incoming.sequence,
            server_cmd_seq: core.server_command_sequence,
            reliable_seq: core.reliable_sequence,
            reliable_ack: core.reliable_acknowledge,
            snap_valid: core.snap.summary.valid,
            snap_time: core.snap.summary.server_time_ms,
            snap_number: core.snap.summary.message_num,
            num_entities: core.snap.entities.len() as i32,
            entities_hash,
            strings_hash,
            ps_origin: [float(5), float(6), float(7)],
            ps_velocity: [float(8), float(9), float(10)],
            ps_angles: [float(38), float(39), float(40)],
            ps_command_time: word(0),
            ps_pm_type: word(1),
            ps_ground: word(17),
            ps_weapon: word(36),
            ps_viewheight: word(41),
            ps_stats: row(46),
            ps_persistant: row(62),
            ps_ammo: row(94),
            ps_powerups: row(78),
        });
        self.demo_server_time = core.server_time_ms;
    }

    fn demo_snapshot(&mut self, core: &ClientCore, first: bool) -> Option<u32> {
        if first {
            self.demo.reset_frame();
        }
        if !self.demo.on {
            return None;
        }
        self.demo.frame += 1;
        let frame = self.demo.frame;
        if frame == 0 || frame % 30 != 0 {
            return None;
        }
        let p = &core.snap.player;
        let w = |i: usize| p[i].as_i32();
        let f = |i: usize| p[i].as_f32();
        let snap = DemoSnap {
            snap_time: core.snap.summary.server_time_ms,
            client_num: w(35),
            origin: [f(5), f(6), f(7)],
            velocity: [f(8), f(9), f(10)],
            viewangles: [f(38), f(39), f(40)],
            health: w(46),
            armor: w(49),
            weapon: w(36),
            team: w(65),
            score: w(62),
            pm_type: w(1),
            entities: core
                .snap
                .entities
                .iter()
                .map(|e| DemoEntity {
                    id: e[0].as_i32(),
                    e_type: e[1].as_i32(),
                    client_num: e[42].as_i32(),
                    origin: [e[23].as_f32(), e[24].as_f32(), e[25].as_f32()],
                    traj_base: [e[6].as_f32(), e[7].as_f32(), e[8].as_f32()],
                    traj_delta: [e[9].as_f32(), e[10].as_f32(), e[11].as_f32()],
                    tr_type: e[3].as_i32(),
                    weapon: e[48].as_i32(),
                    model_index: e[40].as_i32(),
                    event: e[45].as_i32(),
                })
                .collect(),
        };
        self.demo.state_sample(core.server_time_ms, &snap);
        Some(frame as u32)
    }

    fn drain(&mut self, out: &mut Drained) {
        // Buffer ledger output: an OPFS append per frame
        // paces the whole match in the browser. Flush at
        // 256 KiB or when DONE is queued, in request order
        // before the DONE line.
        let match_done = self
            .match_ledger
            .console
            .iter()
            .any(|l| l.contains("HARNESS_MATCH_DONE") || l.contains("HARNESS_MATCH_FAULT"));
        let transcript_done = self
            .transcript
            .console
            .iter()
            .any(|l| l.contains("HARNESS_TRANSCRIPT_DONE"));
        let pending = self.match_ledger.out.len() - self.match_file_written;
        if pending > 0 && (match_done || pending >= 262144) {
            let start = self.match_file_written;
            out.files.push(FileChunk {
                path: self.match_ledger.out_path.clone(),
                text: String::from(&self.match_ledger.out[start..]),
                first: start == 0,
            });
            self.match_file_written = self.match_ledger.out.len();
        }
        let pending = self.transcript.out.len() - self.transcript_file_written;
        if pending > 0 && (transcript_done || pending >= 262144) {
            let start = self.transcript_file_written;
            out.files.push(FileChunk {
                path: self.transcript.out_path.clone(),
                text: String::from(&self.transcript.out[start..]),
                first: start == 0,
            });
            self.transcript_file_written = self.transcript.out.len();
        }
        out.lines.append(&mut self.demo.lines);
        out.lines.append(&mut self.match_ledger.console);
        out.lines.append(&mut self.transcript.console);
    }

    fn flush_transcript(&mut self) {
        self.transcript.flush();
    }

    fn guest_load(
        &mut self,
        guest: Guest,
        memory: &[u8],
        restart: bool,
        code_len: i32,
        stack: i32,
    ) {
        self.transcript
            .on_load(vm_kind(guest), memory, restart, code_len, stack);
    }

    fn guest_free(&mut self, guest: Guest) {
        self.transcript.on_free(vm_kind(guest));
    }

    fn ui_call(&mut self, after: bool, export: (i32, [i32; 3], usize), memory: &[u8], value: i32) {
        if after {
            self.ui_depth = self.ui_depth.saturating_sub(1);
            self.transcript
                .after_call(VmKind::Ui, value, self.ui_depth, memory);
        } else {
            let (id, args, arity) = export;
            self.transcript
                .before_call(VmKind::Ui, id, &args[..arity], self.ui_depth, memory);
            self.ui_depth += 1;
        }
    }

    fn cgame_call(
        &mut self,
        after: bool,
        export: (i32, [i32; 3], usize),
        memory: &[u8],
        value: i32,
    ) {
        if after {
            self.cgame_depth = self.cgame_depth.saturating_sub(1);
            self.transcript
                .after_call(VmKind::Cgame, value, self.cgame_depth, memory);
            self.cgame_memory_hash = hash_guest(memory);
            self.cgame_memory_valid = true;
        } else {
            let (id, args, arity) = export;
            self.transcript.before_call(
                VmKind::Cgame,
                id,
                &args[..arity],
                self.cgame_depth,
                memory,
            );
            self.cgame_depth += 1;
        }
    }

    fn game_call(&mut self, after: bool, call: VmExport, depth: usize, memory: &[u8], value: i32) {
        let depth = depth.saturating_sub(1);
        if after {
            self.transcript
                .after_call(VmKind::Game, value, depth, memory);
        } else {
            self.transcript.before_call(
                VmKind::Game,
                call.id,
                &call.args[..call.arity],
                depth,
                memory,
            );
        }
    }

    fn trap(&mut self, guest: Guest, trap: &Trap, memory: &[u8]) {
        if guest == Guest::Ui
            && trap.number == UI_DRAW_STRETCH_PIC
            && self.ui_cursor_shader == Some(trap.arg(9))
        {
            let f = |i| f32::from_bits(trap.arg(i) as u32);
            self.ui_cursor = Some((f(1) + f(3) / 2.0, f(2) + f(4) / 2.0));
        }
        self.transcript
            .before_trap(vm_kind(guest), trap.number, &trap_args(trap), memory);
    }

    fn trap_answered(&mut self, guest: Guest, trap: &Trap, memory: &[u8], value: i32) {
        if guest == Guest::Ui
            && trap.number == UI_REGISTER_SHADER_NOMIP
            && guest_str(memory, trap.arg(1)) == UI_CURSOR_SHADER
        {
            self.ui_cursor_shader = Some(value);
        }
        self.transcript.after_trap(vm_kind(guest), value, memory);
    }

    fn cgame_trap_answered(&mut self, trap: &Trap, guest: &dyn GuestAccess, value: i32) {
        let demo_time = self.demo_server_time;
        match trap.number {
            34 => {
                let name = String::from_utf8_lossy(&guest.string(trap.arg(1) as u32)).into_owned();
                self.demo.register_sound(value, &name);
            }
            28 => self
                .demo
                .sound_handle("start", trap.arg(2), trap.arg(3), trap.arg(4), demo_time),
            29 => self
                .demo
                .sound_handle("local", -1, trap.arg(2), trap.arg(1), demo_time),
            30 => self
                .demo
                .sound_handle("looping", trap.arg(1), 0, trap.arg(4), demo_time),
            35 => {
                let file = String::from_utf8_lossy(&guest.string(trap.arg(2) as u32)).into_owned();
                self.demo.sound("background", -1, 0, &file, demo_time);
            }
            _ => {}
        }
        self.match_ledger
            .cgame_trap(trap, value, guest, &mut self.net);
    }

    fn game_trap(
        &mut self,
        trap: &Trap,
        ret: i32,
        guest: &dyn GuestAccess,
        bots: &mut BotDispatch,
    ) {
        self.match_ledger.game_trap(trap, ret, guest);
        if ret == 0 || (trap.number != 535 && trap.number != 536) {
            return;
        }
        let handle = trap.arg(1);
        let Some(goal) = bots.top_goal(handle) else {
            return;
        };
        let candidate = trap.number == 535 && bots.spoil_candidate(handle);
        let row = GoalRow {
            origin: goal.origin,
            areanum: goal.areanum,
            entitynum: goal.entitynum,
            number: goal.number,
            flags: goal.flags,
        };
        let taken = self
            .match_ledger
            .goal_line_rust(trap.number == 536, handle, &row, candidate);
        if trap.number == 535 {
            bots.spoil_goal_gated(handle, taken);
        }
    }

    fn usercmd(&mut self, seat: usize, loopback: bool, cmd: &mut runtime::server::UserCmd) {
        self.match_ledger
            .usercmd(seat, cmd, &mut self.net, loopback);
    }

    fn entity_fault(&mut self, bots_in_play: &[usize]) -> Option<usize> {
        self.match_ledger.entity_fault(bots_in_play)
    }

    fn tick(&mut self, tick: &HarnessTick) -> (i32, i32) {
        if self.cgame_memory_valid {
            self.match_ledger.cgame_memory_hash = self.cgame_memory_hash;
        }
        self.match_ledger
            .tick(tick, &mut self.net, self.client_net.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_print_quotes_hash() {
        let mut s = Stream::default();
        s.add(b"abc");
        let mut out = String::new();
        s.print(&mut out, "packets");
        assert!(out.starts_with("\"packets\":[1,\""), "{out}");
        assert!(out.ends_with("\"],"), "{out}");
    }

    #[test]
    fn net_schedule_draws_and_holds() {
        let mut net = NetHarness::default();
        net.configure("4243 0 100 0 0 0 2 0 none", 460, 0, true)
            .unwrap();
        let mut out = String::new();
        assert!(net.send(&mut out, 10, NS_SERVER, &[1, 2, 3], false, 1000, 50));
        assert!(out.contains("\"delay\":2"), "{out}");
        assert!(net.receive(NS_CLIENT, 1099).is_empty());
        assert_eq!(net.receive(NS_CLIENT, 1100).len(), 1);
    }

    #[test]
    fn net_predict_fault_turns_and_drives_loopback_only() {
        let mut net = NetHarness::default();
        net.configure("4243 100 340 200 150 250 2 2 predict", 460, 0, true)
            .unwrap();
        let mut cmd = runtime::server::UserCmd::default();
        net.usercmd(339, true, &mut cmd);
        assert_eq!(cmd.angles[1], 0);
        assert_eq!(cmd.forward, 0);
        net.usercmd(340, false, &mut cmd);
        assert_eq!(cmd.angles[1], 0);
        assert_eq!(cmd.forward, 0);
        net.usercmd(340, true, &mut cmd);
        assert_eq!(cmd.angles[1], 1820);
        assert_eq!(cmd.forward, 127);
    }

    #[test]
    fn net_drop_fault_and_off_bypass() {
        let mut net = NetHarness::default();
        net.configure("1 0 100 1000 0 0 0 0 none", 10, 0, true)
            .unwrap();
        let mut out = String::new();
        assert!(net.send(&mut out, 5, NS_CLIENT, &[9], false, 0, 50));
        assert!(out.contains("\"delay\":-1"), "{out}");
        assert!(!net.send(&mut out, 5, NS_CLIENT, &[9], true, 0, 50));
    }
}
