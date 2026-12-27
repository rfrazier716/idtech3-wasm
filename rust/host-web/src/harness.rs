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

use runtime::server_host::{GuestAccess, HarnessTick, Trap};

pub const NS_CLIENT: i32 = 0;
pub const NS_SERVER: i32 = 1;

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

/// Shared harness state: one observer set, cloned into
/// composition, guest services, and the server engine.
pub type SharedHarness = alloc::rc::Rc<core::cell::RefCell<Harness>>;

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
    /// Startup cvars composition latches before first
    /// guest load, in set order. Values stay strings so
    /// presence (harness_vclock) is distinct from zero.
    pub cvars: alloc::collections::BTreeMap<String, String>,
    pub cvar_order: Vec<(String, String)>,
    pub configured: bool,
    pub fatal: Option<String>,
    pub cgame_depth: usize,
    pub ui_depth: usize,
    pub demo_server_time: i32,
    pub match_file_written: usize,
    pub transcript_file_written: usize,
}

impl Harness {
    pub fn shared() -> SharedHarness {
        alloc::rc::Rc::new(core::cell::RefCell::new(Harness::default()))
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
