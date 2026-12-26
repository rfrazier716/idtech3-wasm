//! Push-cube cgame trap sink: just enough engine to drive the cgame
//! module natively through rust/qvm. Deterministic snapshots (own
//! player, cube mover, other player, one ignored entity), usercmds,
//! glconfig, and gameState in; every scene submission logged with
//! float bit patterns and full refEntity/refdef bytes, so the Rust
//! and C modules' transcripts can be compared exactly. This is a
//! check fixture, not an engine: the in-engine proof is the pk3 run.

use crate::{read_cstr, word_at};
use abi::{Word, VMMAIN_ARGS};
use qvm::{Activation, Exit, GuestMemory, Module};
use std::collections::BTreeMap;

// Snapshot/entityState/playerState field offsets (guest
// pushcube-cgame types.rs assertions).
const SNAP_SERVER_TIME: usize = 8;
const SNAP_AREAMASK: usize = 12;
const SNAP_PS: usize = 44;
const SNAP_NUM_ENTITIES: usize = 512;
const SNAP_ENTITIES: usize = 516;
const SNAP_SERVER_COMMAND_SEQUENCE: usize = 53768;
const SNAP_SIZE: usize = 53772;
const ENT_SIZE: usize = 208;
const ES_NUMBER: usize = 0;
const ES_E_TYPE: usize = 4;
const ES_ORIGIN: usize = 92;
const ES_ANGLES: usize = 116;
const ES_MODELINDEX: usize = 160;
const PS_ORIGIN: usize = 20;
const PS_VELOCITY: usize = 32;
const PS_VIEWANGLES: usize = 152;
const PS_VIEWHEIGHT: usize = 164;
const GAMESTATE_SIZE: usize = 20100;
const GLCONFIG_SIZE: usize = 11332;
const GLCONFIG_VID_WIDTH: usize = 11304;
const REF_ENTITY_SIZE: usize = 140;
const REFDEF_SIZE: usize = 368;

const ET_GENERAL: i32 = 0;
const ET_PLAYER: i32 = 1;
const ET_MOVER: i32 = 4;

pub struct Sink {
    snapshot_num: i32,
    snapshot_time: i32,
    cmd_num: i32,
    models: BTreeMap<String, i32>,
    shaders: BTreeMap<String, i32>,
    pub log: Vec<String>,
}

impl Sink {
    pub fn new() -> Sink {
        Sink {
            snapshot_num: 0,
            snapshot_time: 0,
            cmd_num: 0,
            models: BTreeMap::new(),
            shaders: BTreeMap::new(),
            log: Vec::new(),
        }
    }

    fn write_i32(&self, mem: &mut GuestMemory, addr: usize, v: i32) {
        mem.host_data_mut()[addr..addr + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn write_f32(&self, mem: &mut GuestMemory, addr: usize, v: f32) {
        self.write_i32(mem, addr, v.to_bits() as i32);
    }
    fn write_vec3(&self, mem: &mut GuestMemory, addr: usize, v: [f32; 3]) {
        for i in 0..3 {
            self.write_f32(mem, addr + 4 * i, v[i]);
        }
    }
    fn zero(&self, mem: &mut GuestMemory, addr: usize, len: usize) {
        for b in &mut mem.host_data_mut()[addr..addr + len] {
            *b = 0;
        }
    }
    fn hex(&self, mem: &GuestMemory, addr: usize, len: usize) -> String {
        mem.host_data()[addr..addr + len]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn handle(&mut self, table: &mut BTreeMap<String, i32>, base: i32,
              name: &str) -> i32 {
        let next = base + table.len() as i32;
        *table.entry(name.to_string()).or_insert(next)
    }

    /// Fill one deterministic snapshot. Frame k (snapshot 2+k): the
    /// player runs +x, the cube slides +x slower, another player
    /// stands at yaw 45, and an ET_GENERAL entity must be ignored.
    fn fill_snapshot(&self, mem: &mut GuestMemory, addr: usize, num: i32) {
        let k = num - 2;
        self.zero(mem, addr, SNAP_SIZE);
        self.write_i32(mem, addr + SNAP_SERVER_TIME, 950 + 50 * k);
        for i in 0..32 {
            mem.host_data_mut()[addr + SNAP_AREAMASK + i] = i as u8;
        }
        let ps = addr + SNAP_PS;
        self.write_vec3(mem, ps + PS_ORIGIN,
                        [-160.0 + 8.0 * k as f32, 0.0, 24.0]);
        self.write_vec3(mem, ps + PS_VELOCITY, [160.0, 0.0, 0.0]);
        self.write_vec3(mem, ps + PS_VIEWANGLES, [0.0, 0.0, 0.0]);
        self.write_i32(mem, ps + PS_VIEWHEIGHT, 26);
        self.write_i32(mem, addr + SNAP_NUM_ENTITIES, 4);
        self.write_i32(mem, addr + SNAP_SERVER_COMMAND_SEQUENCE, 11 + k);

        let entities: [(i32, i32, [f32; 3], [f32; 3], i32); 4] = [
            (0, ET_PLAYER, [-160.0 + 8.0 * k as f32, 0.0, 24.0],
             [0.0, 0.0, 0.0], 0),
            (64, ET_MOVER, [4.0 * k as f32, 0.0, 0.0], [0.0; 3], 1),
            (1, ET_PLAYER, [0.0, 64.0, 24.0], [0.0, 45.0, 0.0], 0),
            (65, ET_GENERAL, [10.0, 10.0, 10.0], [0.0; 3], 0),
        ];
        for (i, (number, e_type, origin, angles, modelindex)) in
            entities.iter().enumerate()
        {
            let ent = addr + SNAP_ENTITIES + i * ENT_SIZE;
            self.write_i32(mem, ent + ES_NUMBER, *number);
            self.write_i32(mem, ent + ES_E_TYPE, *e_type);
            self.write_vec3(mem, ent + ES_ORIGIN, *origin);
            self.write_vec3(mem, ent + ES_ANGLES, *angles);
            self.write_i32(mem, ent + ES_MODELINDEX, *modelindex);
        }
    }

    /// Answer one trap. Returns None when the activation is dropped.
    fn answer(&mut self, mem: &mut GuestMemory, args: u32) -> Option<i32> {
        let number = word_at(mem, args);
        let a: Vec<i32> = (1..=10).map(|i| word_at(mem, args + 4 * i)).collect();
        let f = |i: usize| f32::from_bits(a[i] as u32);
        Some(match number {
            0 => {
                self.log.push(format!(
                    "trap_Print {:?}", read_cstr(mem, a[0] as u32)));
                0
            }
            1 => {
                self.log.push(format!(
                    "trap_Error {:?}", read_cstr(mem, a[0] as u32)));
                return None;
            }
            18 => {
                self.log.push(format!(
                    "trap_CM_LoadMap {:?}", read_cstr(mem, a[0] as u32)));
                0
            }
            36 => {
                self.log.push(format!(
                    "trap_R_LoadWorldMap {:?}", read_cstr(mem, a[0] as u32)));
                0
            }
            37 => {
                let name = read_cstr(mem, a[0] as u32);
                let mut table = std::mem::take(&mut self.models);
                let handle = self.handle(&mut table, 100, &name);
                self.models = table;
                self.log.push(format!(
                    "trap_R_RegisterModel {name:?} -> {handle}"));
                handle
            }
            39 => {
                let name = read_cstr(mem, a[0] as u32);
                let mut table = std::mem::take(&mut self.shaders);
                let handle = self.handle(&mut table, 200, &name);
                self.shaders = table;
                self.log.push(format!(
                    "trap_R_RegisterShader {name:?} -> {handle}"));
                handle
            }
            40 => {
                self.log.push("trap_R_ClearScene".into());
                0
            }
            41 => {
                self.log.push(format!(
                    "trap_R_AddRefEntityToScene {}",
                    self.hex(mem, a[0] as usize, REF_ENTITY_SIZE)));
                0
            }
            44 => {
                self.log.push(format!(
                    "trap_R_RenderScene {}",
                    self.hex(mem, a[0] as usize, REFDEF_SIZE)));
                0
            }
            45 => {
                if a[0] == 0 {
                    self.log.push("trap_R_SetColor null".into());
                } else {
                    let bits: Vec<String> = (0..4)
                        .map(|i| {
                            format!("{:08x}",
                                    word_at(mem, a[0] as u32 + 4 * i) as u32)
                        })
                        .collect();
                    self.log.push(format!(
                        "trap_R_SetColor {}", bits.join(" ")));
                }
                0
            }
            46 => {
                let bits: Vec<String> = (0..8)
                    .map(|i| format!("{:08x}", a[i] as u32))
                    .collect();
                self.log.push(format!(
                    "trap_R_DrawStretchPic {} shader={}",
                    bits.join(" "), a[8]));
                0
            }
            48 => {
                // trap_R_LerpTag: a fixed tag transform, so
                // PositionOnTag math is exercised identically.
                let tag = a[0] as usize;
                self.log.push(format!(
                    "trap_R_LerpTag mod={} start={} end={} frac={:08x} \
                     name={:?}",
                    a[1], a[2], a[3], a[4] as u32,
                    read_cstr(mem, a[5] as u32)));
                self.write_vec3(mem, tag, [1.0, 2.0, 3.0]);
                self.write_vec3(mem, tag + 12, [0.0, 1.0, 0.0]);
                self.write_vec3(mem, tag + 24, [-1.0, 0.0, 0.0]);
                self.write_vec3(mem, tag + 36, [0.0, 0.0, 1.0]);
                1
            }
            49 => {
                self.zero(mem, a[0] as usize, GLCONFIG_SIZE);
                self.write_i32(mem, a[0] as usize + GLCONFIG_VID_WIDTH, 800);
                self.write_i32(mem, a[0] as usize + GLCONFIG_VID_WIDTH + 4,
                               600);
                self.log.push("trap_GetGlconfig 800x600".into());
                0
            }
            50 => {
                let base = a[0] as usize;
                self.zero(mem, base, GAMESTATE_SIZE);
                let info = b"\\mapname\\pushcube\\g_gametype\\0";
                let data = base + 4096;
                mem.host_data_mut()[data..data + info.len()]
                    .copy_from_slice(info);
                self.write_i32(mem, base + 20096, info.len() as i32 + 1);
                self.log.push("trap_GetGameState".into());
                0
            }
            51 => {
                self.write_i32(mem, a[0] as usize, self.snapshot_num);
                self.write_i32(mem, a[1] as usize, self.snapshot_time);
                self.log.push(format!(
                    "trap_GetCurrentSnapshotNumber -> {} {}",
                    self.snapshot_num, self.snapshot_time));
                0
            }
            52 => {
                self.log.push(format!("trap_GetSnapshot {}", a[0]));
                if a[0] > 9000 {
                    0 // aged out of the ring buffer
                } else {
                    self.fill_snapshot(mem, a[1] as usize, a[0]);
                    1
                }
            }
            53 => {
                self.log.push(format!("trap_GetServerCommand {}", a[0]));
                1
            }
            54 => {
                self.log.push(format!(
                    "trap_GetCurrentCmdNumber -> {}", self.cmd_num));
                self.cmd_num
            }
            55 => {
                self.log.push(format!("trap_GetUserCmd {}", a[0]));
                let base = a[1] as usize;
                self.zero(mem, base, 24);
                self.write_i32(mem, base, 1000 + 50 * (a[0] - 1));
                // Yaw grows about a degree per command.
                self.write_i32(mem, base + 8, 182 * (a[0] - 1));
                mem.host_data_mut()[base + 21] = 127; // forwardmove
                mem.host_data_mut()[base + 22] = 32; // rightmove
                1
            }
            // Shared guest libc traps the C module links against
            // (memset/memcpy/strncpy and the math traps resolve to
            // these numbers in the cgame family).
            100 => {
                let base = a[0] as usize;
                let n = a[2].max(0) as usize;
                for b in &mut mem.host_data_mut()[base..base + n] {
                    *b = a[1] as u8;
                }
                a[0]
            }
            101 => {
                let (dst, src, n) =
                    (a[0] as usize, a[1] as usize, a[2].max(0) as usize);
                let bytes: Vec<u8> = mem.host_data()[src..src + n].to_vec();
                mem.host_data_mut()[dst..dst + n].copy_from_slice(&bytes);
                a[0]
            }
            102 => {
                let (dst, src, n) =
                    (a[0] as usize, a[1] as usize, a[2].max(0) as usize);
                let text = read_cstr(mem, src as u32);
                let bytes = text.as_bytes();
                let d = mem.host_data_mut();
                for i in 0..n {
                    d[dst + i] = if i < bytes.len() { bytes[i] } else { 0 };
                }
                a[0]
            }
            103 => f(0).sin().to_bits() as i32,
            104 => f(0).cos().to_bits() as i32,
            105 => f(0).atan2(f(1)).to_bits() as i32,
            106 => f(0).sqrt().to_bits() as i32,
            107 => f(0).floor().to_bits() as i32,
            108 => f(0).ceil().to_bits() as i32,
            111 => f(0).acos().to_bits() as i32,
            n => {
                self.log.push(format!("trap_unknown {n}"));
                0
            }
        })
    }

    pub fn drive(&mut self, module: &mut Module, command: i32, arg0: i32,
                 arg1: i32, arg2: i32) -> Option<i32> {
        let mut args = [Word::from_i32(0); VMMAIN_ARGS];
        args[0] = Word::from_i32(command);
        args[1] = Word::from_i32(arg0);
        args[2] = Word::from_i32(arg1);
        args[3] = Word::from_i32(arg2);
        let size = module.memory_size();
        let (program, data) = module.program_and_data_mut();
        let mut mem = GuestMemory::new(data).expect("guest memory");
        let mut act = Activation::enter(&mut mem, size, &args).expect("enter");
        for _ in 0..100_000_000 {
            match act.run(program, &mut mem) {
                Ok(Exit::Return(w)) => return Some(w.as_i32()),
                Ok(Exit::Trap { args: trap_args, .. }) => {
                    let result = self.answer(&mut mem, trap_args)?;
                    act.answer(&mem, Word::from_i32(result)).expect("answer");
                }
                Err(e) => {
                    self.log.push(format!("fault {e:?}"));
                    return None;
                }
            }
        }
        self.log.push("trap limit exceeded".into());
        None
    }
}

/// Drive CG_INIT, `frames` draw frames with fresh snapshots and
/// usercmds, one repeat frame (no new snapshot), one frame whose
/// snapshot aged out, then the remaining exports and an unknown
/// command. Print the transcript.
pub fn run(module: &mut Module, frames: i32) {
    let mut sink = Sink::new();
    println!("memory_size {}", module.memory_size());
    let ret = sink.drive(module, 0, 1, 10, 0); // CG_INIT
    println!("vmMain(0,1,10,0) -> {ret:?}");
    for k in 0..frames {
        sink.snapshot_num = 2 + k;
        sink.snapshot_time = 950 + 50 * k;
        sink.cmd_num = k + 1;
        // Halfway between the previous and current snapshot times,
        // so entity interpolation runs at lerpFrac 0.5.
        let ret = sink.drive(module, 3, 925 + 50 * k, 0, 0);
        println!("vmMain(3,{}) -> {ret:?}", 925 + 50 * k);
    }
    // Repeat frame: same snapshot, same command number.
    let ret = sink.drive(module, 3, 925 + 50 * (frames - 1), 0, 0);
    println!("vmMain(3,repeat) -> {ret:?}");
    // Snapshot aged out: no scene this frame.
    sink.snapshot_num = 9999;
    let ret = sink.drive(module, 3, 2000, 0, 0);
    println!("vmMain(3,aged-out) -> {ret:?}");
    for (cmd, a0, a1) in [
        (2, 0, 0),    // CG_CONSOLE_COMMAND
        (4, 0, 0),    // CG_CROSSHAIR_PLAYER
        (5, 0, 0),    // CG_LAST_ATTACKER
        (6, 65, 1),   // CG_KEY_EVENT
        (7, 3, -2),   // CG_MOUSE_EVENT
        (8, 0, 0),    // CG_EVENT_HANDLING
        (999, 0, 0),  // unknown
        (1, 0, 0),    // CG_SHUTDOWN
    ] {
        let ret = sink.drive(module, cmd, a0, a1, 0);
        println!("vmMain({cmd},{a0},{a1}) -> {ret:?}");
    }
    for line in &sink.log {
        println!("  {line}");
    }
}
