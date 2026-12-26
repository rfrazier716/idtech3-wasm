//! Push-cube trap sink: just enough engine to drive the game module
//! natively through rust/qvm. Entity tokens for the pushcube map, a
//! brush-model answer for the cube, and AABB sweep traces against the
//! room boxes and the cube entity as published through
//! trap_LocateGameData. This is a check fixture, not an engine: the
//! in-engine proof is the pk3 run; this sink gates the guest build
//! and vmMain behavior in the rust-guest check without a browser.

use crate::{read_cstr, word_at};
use abi::{Word, VMMAIN_ARGS};
use qvm::{Activation, Exit, GuestMemory, Module};

const ENTITYNUM_WORLD: i32 = 1022;
const CONTENTS_BODY: i32 = 0x2000000;

// Gentity field offsets (guest/pushcube-game types.rs assertions).
const S_ORIGIN: usize = 92;
const S_MODELINDEX: usize = 160;
const R_LINKED: usize = 416;
const R_BMODEL: usize = 432;
const R_MINS: usize = 436;
const R_MAXS: usize = 448;
const R_CONTENTS: usize = 460;
const R_CURRENT_ORIGIN: usize = 488;

fn tokens() -> Vec<&'static str> {
    vec![
        "{", "classname", "worldspawn", "}",
        "{", "classname", "light", "origin", "0 0 200", "light", "300", "}",
        "{", "classname", "func_pushcube", "origin", "0 0 32",
        "targetname", "pushcube", "model", "*1", "}",
        "{", "classname", "info_player_deathmatch", "origin", "-160 0 24",
        "angle", "0", "}",
    ]
}

pub struct Sink {
    tokens: Vec<&'static str>,
    next_token: usize,
    ents_base: usize,
    num_ents: usize,
    ent_stride: usize,
    clients_base: usize,
    cmd_time: i32,
    pub log: Vec<String>,
}

impl Sink {
    pub fn new() -> Sink {
        Sink {
            tokens: tokens(),
            next_token: 0,
            ents_base: 0,
            num_ents: 0,
            ent_stride: 0,
            clients_base: 0,
            cmd_time: 1000,
            log: Vec::new(),
        }
    }

    fn read_f32(&self, mem: &GuestMemory, addr: usize) -> f32 {
        f32::from_bits(word_at(mem, addr as u32) as u32)
    }
    fn read_vec3(&self, mem: &GuestMemory, addr: usize) -> [f32; 3] {
        [
            self.read_f32(mem, addr),
            self.read_f32(mem, addr + 4),
            self.read_f32(mem, addr + 8),
        ]
    }
    fn write_i32(&self, mem: &mut GuestMemory, addr: usize, v: i32) {
        mem.host_data_mut()[addr..addr + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn write_f32(&self, mem: &mut GuestMemory, addr: usize, v: f32) {
        self.write_i32(mem, addr, v.to_bits() as i32);
    }

    fn ent_addr(&self, idx: usize) -> usize {
        self.ents_base + idx * self.ent_stride
    }

    /// Boxes to trace against: room shell plus linked cube entities
    /// (contents -1) and, when the mask asks, player bodies.
    fn boxes(&self, mem: &GuestMemory, pass: i32, mask: i32) -> Vec<(i32, [f32; 3], [f32; 3])> {
        let mut out = vec![
            // floor, ceiling, east, west, north, south
            (ENTITYNUM_WORLD, [-272.0, -272.0, -16.0], [272.0, 272.0, 0.0]),
            (ENTITYNUM_WORLD, [-272.0, -272.0, 256.0], [272.0, 272.0, 272.0]),
            (ENTITYNUM_WORLD, [256.0, -272.0, -16.0], [272.0, 272.0, 272.0]),
            (ENTITYNUM_WORLD, [-272.0, -272.0, -16.0], [-256.0, 272.0, 272.0]),
            (ENTITYNUM_WORLD, [-272.0, 256.0, -16.0], [272.0, 272.0, 272.0]),
            (ENTITYNUM_WORLD, [-272.0, -272.0, -16.0], [272.0, -256.0, 272.0]),
        ];
        if self.ent_stride == 0 {
            return out;
        }
        for idx in 0..self.num_ents {
            if idx as i32 == pass {
                continue;
            }
            let base = self.ent_addr(idx);
            let linked = word_at(mem, (base + R_LINKED) as u32);
            let contents = word_at(mem, (base + R_CONTENTS) as u32);
            if linked == 0 || contents == 0 || contents & mask == 0 {
                continue;
            }
            let origin = self.read_vec3(mem, base + R_CURRENT_ORIGIN);
            let mins = self.read_vec3(mem, base + R_MINS);
            let maxs = self.read_vec3(mem, base + R_MAXS);
            out.push((
                idx as i32,
                [
                    origin[0] + mins[0],
                    origin[1] + mins[1],
                    origin[2] + mins[2],
                ],
                [
                    origin[0] + maxs[0],
                    origin[1] + maxs[1],
                    origin[2] + maxs[2],
                ],
            ));
        }
        let _ = CONTENTS_BODY;
        out
    }

    fn trace(&self, mem: &mut GuestMemory, args: u32) {
        let results = word_at(mem, args + 4) as usize;
        let start = self.read_vec3(mem, word_at(mem, args + 8) as usize);
        let mins = self.read_vec3(mem, word_at(mem, args + 12) as usize);
        let maxs = self.read_vec3(mem, word_at(mem, args + 16) as usize);
        let end = self.read_vec3(mem, word_at(mem, args + 20) as usize);
        let pass = word_at(mem, args + 24);
        let mask = word_at(mem, args + 28);

        let mut best_fraction = 1.0f32;
        let mut best_entity = ENTITYNUM_WORLD;
        let mut best_normal = [0.0f32; 3];
        let mut startsolid = 0;
        for (entity, bmin, bmax) in self.boxes(mem, pass, mask) {
            // Minkowski expansion: sweep the start point against the
            // box grown by the trace box.
            let lo = [bmin[0] - maxs[0], bmin[1] - maxs[1], bmin[2] - maxs[2]];
            let hi = [bmax[0] - mins[0], bmax[1] - mins[1], bmax[2] - mins[2]];
            if (0..3).all(|i| start[i] > lo[i] && start[i] < hi[i]) {
                startsolid = 1;
                best_fraction = 0.0;
                best_entity = entity;
                continue;
            }
            let mut tmin = f32::NEG_INFINITY;
            let mut tmax = 1.0f32;
            let mut axis = usize::MAX;
            let mut sign = 0.0f32;
            let mut hit = true;
            for i in 0..3 {
                let d = end[i] - start[i];
                if d.abs() < 1e-9 {
                    if start[i] < lo[i] || start[i] > hi[i] {
                        hit = false;
                        break;
                    }
                } else {
                    let inv = 1.0 / d;
                    let mut t0 = (lo[i] - start[i]) * inv;
                    let mut t1 = (hi[i] - start[i]) * inv;
                    let mut s = -1.0f32;
                    if t0 > t1 {
                        core::mem::swap(&mut t0, &mut t1);
                        s = 1.0;
                    }
                    if t0 >= tmin {
                        tmin = t0;
                        axis = i;
                        sign = s;
                    }
                    tmax = tmax.min(t1);
                    if tmin > tmax {
                        hit = false;
                        break;
                    }
                }
            }
            if hit && axis != usize::MAX && tmin >= 0.0 && tmin < best_fraction {
                best_fraction = tmin;
                best_entity = entity;
                best_normal = [0.0; 3];
                best_normal[axis] = sign;
            }
        }
        if startsolid != 0 {
            best_fraction = 0.0;
        }
        if std::env::var("PUSHCUBE_TRACE_DEBUG").is_ok() {
            eprintln!("trace start={start:?} mins={mins:?} maxs={maxs:?} end={end:?} pass={pass} mask={mask:x} frac={best_fraction} ent={best_entity} solid={startsolid}");
        }
        let endpos = [
            start[0] + best_fraction * (end[0] - start[0]),
            start[1] + best_fraction * (end[1] - start[1]),
            start[2] + best_fraction * (end[2] - start[2]),
        ];
        self.write_i32(mem, results, startsolid); // allsolid mirrors startsolid here
        self.write_i32(mem, results + 4, startsolid);
        self.write_f32(mem, results + 8, best_fraction);
        for i in 0..3 {
            self.write_f32(mem, results + 12 + 4 * i, endpos[i]);
            self.write_f32(mem, results + 24 + 4 * i, best_normal[i]);
        }
        self.write_f32(mem, results + 36, 0.0); // plane dist
        self.write_i32(mem, results + 44, 0); // surfaceFlags
        self.write_i32(mem, results + 48, 1); // contents
        self.write_i32(mem, results + 52, best_entity);
    }

    /// Answer one trap. Returns None when the activation is dropped.
    fn answer(&mut self, mem: &mut GuestMemory, args: u32) -> Option<i32> {
        let number = word_at(mem, args);
        let a1 = word_at(mem, args + 4);
        let a2 = word_at(mem, args + 8);
        let a3 = word_at(mem, args + 12);
        let a4 = word_at(mem, args + 16);
        let a5 = word_at(mem, args + 20);
        Some(match number {
            0 => {
                self.log
                    .push(format!("trap_Print {:?}", read_cstr(mem, a1 as u32)));
                0
            }
            1 => {
                self.log
                    .push(format!("trap_Error {:?}", read_cstr(mem, a1 as u32)));
                return None;
            }
            6 => 8, // sv_maxclients
            15 => {
                self.ents_base = a1 as usize;
                self.num_ents = a2 as usize;
                self.ent_stride = a3 as usize;
                self.clients_base = a4 as usize;
                0
            }
            18 => {
                self.log.push(format!(
                    "trap_SetConfigstring {a1} {:?}",
                    read_cstr(mem, a2 as u32)
                ));
                0
            }
            23 => {
                // trap_SetBrushModel: cube model *1 bounds as the
                // engine reports them, centered on the brush origin
                // and expanded by one for linking (observed in the
                // engine console: (-33 -33 -33)..(33 33 33)).
                let ent = a1 as usize;
                let model = read_cstr(mem, a2 as u32);
                self.log.push(format!("trap_SetBrushModel {model:?}"));
                let index: i32 = model.trim_start_matches('*').parse().unwrap_or(0);
                self.write_i32(mem, ent + S_MODELINDEX, index);
                self.write_i32(mem, ent + R_BMODEL, 1);
                for (i, v) in [-33.0, -33.0, -33.0].iter().enumerate() {
                    self.write_f32(mem, ent + R_MINS + 4 * i, *v);
                }
                for (i, v) in [33.0, 33.0, 33.0].iter().enumerate() {
                    self.write_f32(mem, ent + R_MAXS + 4 * i, *v);
                }
                self.write_i32(mem, ent + R_CONTENTS, -1);
                self.write_i32(mem, ent + R_LINKED, 1);
                0
            }
            24 => {
                self.trace(mem, args);
                0
            }
            30 => {
                self.write_i32(mem, a1 as usize + R_LINKED, 1);
                0
            }
            31 => {
                self.write_i32(mem, a1 as usize + R_LINKED, 0);
                0
            }
            36 => {
                self.cmd_time += 50;
                let base = a2 as usize;
                let d = mem.host_data_mut();
                for b in &mut d[base..base + 24] {
                    *b = 0;
                }
                d[base..base + 4].copy_from_slice(&self.cmd_time.to_le_bytes());
                d[base + 21] = 127; // forwardmove
                0
            }
            37 => {
                if self.next_token >= self.tokens.len() {
                    0
                } else {
                    let token = self.tokens[self.next_token];
                    self.next_token += 1;
                    let base = a1 as usize;
                    let size = (a2 as usize).min(token.len() + 1);
                    let d = mem.host_data_mut();
                    d[base..base + size - 1].copy_from_slice(&token.as_bytes()[..size - 1]);
                    d[base + size - 1] = 0;
                    1
                }
            }
            // Shared guest libc traps the C module links against
            // (bg_lib memset/memcpy/strncpy resolve to these).
            100 => {
                let base = a1 as usize;
                let n = a3.max(0) as usize;
                for b in &mut mem.host_data_mut()[base..base + n] {
                    *b = a2 as u8;
                }
                a1
            }
            101 => {
                let (dst, src, n) = (a1 as usize, a2 as usize, a3.max(0) as usize);
                let bytes: Vec<u8> = mem.host_data()[src..src + n].to_vec();
                mem.host_data_mut()[dst..dst + n].copy_from_slice(&bytes);
                a1
            }
            102 => {
                let (dst, src, n) = (a1 as usize, a2 as usize, a3.max(0) as usize);
                let text = read_cstr(mem, src as u32);
                let bytes = text.as_bytes();
                let d = mem.host_data_mut();
                for i in 0..n {
                    d[dst + i] = if i < bytes.len() { bytes[i] } else { 0 };
                }
                a1
            }
            103 => f32::from_bits(a1 as u32).sin().to_bits() as i32,
            104 => f32::from_bits(a1 as u32).cos().to_bits() as i32,
            105 => f32::from_bits(a2 as u32)
                .atan2(f32::from_bits(a1 as u32))
                .to_bits() as i32,
            106 => f32::from_bits(a1 as u32).sqrt().to_bits() as i32,
            110 => f32::from_bits(a1 as u32).floor().to_bits() as i32,
            111 => f32::from_bits(a1 as u32).ceil().to_bits() as i32,
            n => {
                self.log.push(format!("trap_unknown {n}"));
                0
            }
        })
        .map(|v| {
            let _ = a5;
            v
        })
    }

    pub fn drive(
        &mut self,
        module: &mut Module,
        command: i32,
        arg0: i32,
        arg1: i32,
        arg2: i32,
    ) -> Option<i32> {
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

    pub fn player_origin(&self, module: &mut Module) -> [f32; 3] {
        let (_program, data) = module.program_and_data_mut();
        let mem = GuestMemory::new(data).expect("guest memory");
        self.read_vec3(&mem, self.clients_base + 20)
    }

    pub fn cube_origin(&self, module: &mut Module) -> [f32; 3] {
        let (_program, data) = module.program_and_data_mut();
        let mem = GuestMemory::new(data).expect("guest memory");
        self.read_vec3(&mem, self.ent_addr(64) + S_ORIGIN)
    }
}

/// Drive init/connect/begin, then `thinks` forward usercmds with a
/// run-frame each, and print the transcript plus final origins.
pub fn run(module: &mut Module, thinks: i32) {
    let mut sink = Sink::new();
    println!("memory_size {}", module.memory_size());
    for (cmd, a0, a1, a2) in [
        (0, 1000, 42, 0), // GAME_INIT
        (2, 0, 1, 0),     // GAME_CLIENT_CONNECT
        (3, 0, 0, 0),     // GAME_CLIENT_BEGIN
    ] {
        let ret = sink.drive(module, cmd, a0, a1, a2);
        println!("vmMain({cmd},{a0},{a1}) -> {ret:?}");
    }
    let mut level_time = 1000;
    for _ in 0..thinks {
        sink.drive(module, 7, 0, 0, 0); // GAME_CLIENT_THINK
        level_time += 50;
        sink.drive(module, 8, level_time, 0, 0); // GAME_RUN_FRAME
    }
    for line in &sink.log {
        println!("  {line}");
    }
    let player = sink.player_origin(module);
    let cube = sink.cube_origin(module);
    println!(
        "player_origin {:.3} {:.3} {:.3}",
        player[0], player[1], player[2]
    );
    println!("cube_origin {:.3} {:.3} {:.3}", cube[0], cube[1], cube[2]);
}
