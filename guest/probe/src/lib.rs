//! Probe guest: push-cube-shaped Rust exercising the core/alloc surface
//! a real game module needs, so the census and translator breadth are
//! measured on realistic code rather than the M0 toy.
//!
//! Commands (game-shaped where the real export exists):
//!   0 GAME_INIT(level_time, random_seed, restart)
//!   8 GAME_RUN_FRAME(level_time)
//!   100 panic, 101 formatting+hashing+map, 102 big structs,
//!   103 math sweep, 104 recursion, 105 reentrancy outer,
//!   106 bench (arg0 = frames), 107 allocator stress,
//!   109 i64/u64 to f32 conversion table + float formatting,
//!   200 nested-only counter (answered by the nested handler)
//! Unknown commands return -1.
#![no_std]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use qvm_runtime::math;
use qvm_runtime::Rng;

qvm_runtime::arena_allocator!(256 * 1024);
qvm_runtime::panic_handler!();

extern "C" {
    fn trap_Print(text: *const u8);
    fn trap_GetUsercmd(client_num: i32, cmd: *mut UserCmd);
    // Probe-only trap: the check runner answers it by re-entering
    // vmMain(200) before returning, exercising nested activation.
    // Number 900 is outside every stock range; it exists only in the
    // check harness trap sink, never in a shipped module.
    fn trap_ProbeReenter() -> i32;
}

fn print(text: &str) {
    // trap_Print wants a NUL-terminated string.
    let mut buf = String::from(text);
    buf.push('\0');
    unsafe { trap_Print(buf.as_ptr()) }
}

// ------------------------------------------------------- shared shapes
// Sizes measured from the C headers in discovery: entityState_t 208,
// playerState_t 468, usercmd_t 24. repr(C) with 4-byte fields.

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UserCmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forwardmove: i8,
    pub rightmove: i8,
    pub upmove: i8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EntityState {
    pub number: i32,
    pub e_type: i32,
    pub e_flags: i32,
    pub pos: [f32; 9], // trajectory-shaped block
    pub apos: [f32; 9],
    pub time: i32,
    pub time2: i32,
    pub origin: [f32; 3],
    pub origin2: [f32; 3],
    pub angles: [f32; 3],
    pub angles2: [f32; 3],
    pub other_entity_num: i32,
    pub other_entity_num2: i32,
    pub ground_entity_num: i32,
    pub constant_light: i32,
    pub loop_sound: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    pub client_num: i32,
    pub frame: i32,
    pub solid: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
    pub generic1: i32,
}

impl Default for EntityState {
    fn default() -> Self {
        EntityState {
            number: 0,
            e_type: 0,
            e_flags: 0,
            pos: [0.0; 9],
            apos: [0.0; 9],
            time: 0,
            time2: 0,
            origin: [0.0; 3],
            origin2: [0.0; 3],
            angles: [0.0; 3],
            angles2: [0.0; 3],
            other_entity_num: 0,
            other_entity_num2: 0,
            ground_entity_num: 0,
            constant_light: 0,
            loop_sound: 0,
            modelindex: 0,
            modelindex2: 0,
            client_num: 0,
            frame: 0,
            solid: 0,
            event: 0,
            event_parm: 0,
            powerups: 0,
            weapon: 0,
            legs_anim: 0,
            torso_anim: 0,
            generic1: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlayerState {
    pub command_time: i32,
    pub pm_type: i32,
    pub bob_cycle: i32,
    pub pm_flags: i32,
    pub pm_time: i32,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub weapon_time: i32,
    pub gravity: i32,
    pub speed: i32,
    pub delta_angles: [i32; 3],
    pub ground_entity_num: i32,
    pub legs_timer: i32,
    pub legs_anim: i32,
    pub torso_timer: i32,
    pub torso_anim: i32,
    pub movement_dir: i32,
    pub grapple_point: [f32; 3],
    pub e_flags: i32,
    pub event_sequence: i32,
    pub events: [i32; 2],
    pub event_parms: [i32; 2],
    pub external_event: i32,
    pub external_event_parm: i32,
    pub external_event_time: i32,
    pub client_num: i32,
    pub weapon: i32,
    pub weaponstate: i32,
    pub viewangles: [f32; 3],
    pub viewheight: i32,
    pub damage_event: i32,
    pub damage_yaw: i32,
    pub damage_pitch: i32,
    pub damage_count: i32,
    pub stats: [i32; 16],
    pub persistant: [i32; 16],
    pub powerups: [i32; 16],
    pub ammo: [i32; 16],
    pub generic1: i32,
    pub loop_sound: i32,
    pub jumppad_ent: i32,
    pub ping: i32,
    pub pmove_framecount: i32,
    pub jumppad_frame: i32,
    pub entity_event_sequence: i32,
}

impl Default for PlayerState {
    fn default() -> Self {
        // SAFETY: all fields are plain data; zero is a valid value.
        unsafe { core::mem::zeroed() }
    }
}

const _: () = assert!(core::mem::size_of::<UserCmd>() == 24);
const _: () = assert!(core::mem::size_of::<EntityState>() == 208);
const _: () = assert!(core::mem::size_of::<PlayerState>() == 468);

// ---------------------------------------------------------------- state

struct Game {
    rng: Rng,
    frame: i32,
    entities: Vec<EntityState>,
    player: PlayerState,
    score: i32,
}

qvm_runtime::guest_state!(Game);

fn init(slot: &mut core::mem::MaybeUninit<Game>, args: &[i32; 13]) {
    // GAME_INIT(level_time, random_seed, restart): seed is args[2].
    slot.write(Game {
        rng: Rng::new(args[2]),
        frame: 0,
        entities: Vec::new(),
        player: PlayerState::default(),
        score: 0,
    });
}

fn nested(args: &[i32; 13]) -> i32 {
    // Re-entrant activation: no access to Game state by construction.
    // A separate atomic counter proves the nested call ran and that
    // outer state survives it.
    use core::sync::atomic::{AtomicI32, Ordering};
    static NESTED_COUNT: AtomicI32 = AtomicI32::new(0);
    if args[0] == 200 {
        NESTED_COUNT.fetch_add(1, Ordering::Relaxed) + 1000
    } else {
        -2
    }
}

// ------------------------------------------------------------- exercises

fn formatting_hashing_map(game: &mut Game) -> i32 {
    let mut map: BTreeMap<String, i32> = BTreeMap::new();
    for i in 0..32 {
        let key = format!("entity_{:03}", i);
        map.insert(key, i * i);
    }
    let mut total = 0i32;
    for (k, v) in map.iter() {
        // FNV-1a 64: deterministic, no deprecated SipHasher, and the
        // wrapping i64 multiply is part of the census surface.
        let mut hash: u64 = 0xcbf29ce484222325;
        for byte in k.bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        total = total.wrapping_add((hash & 0xffff) as i32);
        total = total.wrapping_add(*v);
    }
    let text = format!(
        "probe: frame {} entities {} score {} pi {:.3}\n",
        game.frame,
        map.len(),
        game.score,
        core::f32::consts::PI
    );
    print(&text);
    // str handling: split, parse, trim.
    let parsed: i32 = "  1234 ".trim().parse().unwrap_or(-1);
    let words = "func_pushcube origin angles".split_whitespace().count() as i32;
    total.wrapping_add(parsed).wrapping_add(words)
}

fn big_structs(game: &mut Game) -> i32 {
    // By-value copies of the big shared structs (shadow-stack traffic),
    // slice copy/fill over entity arrays, sort by a field.
    let mut ps = game.player;
    ps.origin = [10.0, 20.0, 30.0];
    ps.velocity = [1.5, -2.5, 3.5];
    ps.stats[3] = 77;
    game.player = ps;

    if game.entities.is_empty() {
        for i in 0..64 {
            let mut e = EntityState::default();
            e.number = i;
            e.origin = [i as f32, (i * 2) as f32, 0.0];
            e.solid = 0x1000 + i;
            game.entities.push(e);
        }
    }
    let mut copy: Vec<EntityState> = Vec::new();
    copy.resize(64, EntityState::default());
    copy.copy_from_slice(&game.entities);
    copy.sort_by_key(|e| -e.number);
    let mut checksum = 0i32;
    for e in copy.iter() {
        checksum = checksum.wrapping_add(e.number * 31 + e.solid);
        checksum = checksum.wrapping_add(e.origin[0] as i32);
    }
    let mut buf = [0u8; 256];
    buf.fill(0xAB);
    buf[10..20].copy_from_slice(b"pushcube!!");
    checksum.wrapping_add(buf.iter().map(|b| *b as i32).sum::<i32>())
}

fn math_sweep(game: &mut Game) -> i32 {
    let mut acc = 0.0f32;
    for i in 0..64 {
        let x = (i as f32) * 0.173 - 5.0;
        acc += math::sinf(x) + math::cosf(x * 0.5);
        acc += math::sqrtf(x.abs() + 1.0);
        acc += math::floorf(x) + math::ceilf(x) + math::truncf(x) + math::roundf(x);
        acc += math::atan2f(x, 3.0);
        acc += x.min(2.0).max(-2.0);
        acc += game.rng.range_f32(-1.0, 1.0);
    }
    // i64 arithmetic (hash-shaped): mul, shifts, compare.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for i in 0..64u64 {
        h ^= i.wrapping_mul(0x100_0000_01b3);
        h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 29;
    }
    (acc * 1000.0) as i32 ^ (h >> 32) as i32 ^ h as i32
}

#[inline(never)]
fn recurse(depth: i32, acc: i32) -> i32 {
    // Large-ish frame: a by-value EntityState local per level.
    let mut e = EntityState::default();
    e.number = depth;
    e.origin[0] = depth as f32;
    if depth <= 0 {
        acc + e.number
    } else {
        recurse(depth - 1, acc + e.number + e.origin[0] as i32)
    }
}

fn allocator_stress() -> i32 {
    // Interleaved alloc/free with varied sizes and alignments to work
    // the free list and coalescing.
    let mut keep: Vec<Vec<u8>> = Vec::new();
    let mut total = 0i32;
    for round in 0..16 {
        let mut round_vecs: Vec<Vec<u32>> = Vec::new();
        for i in 0..32 {
            let n = ((round * 32 + i) % 97) + 1;
            let mut v: Vec<u32> = Vec::with_capacity(n);
            for j in 0..n {
                v.push((round * 1000 + i * 10 + j) as u32);
            }
            total = total.wrapping_add(v.iter().sum::<u32>() as i32);
            if i % 3 == 0 {
                keep.push(alloc::vec![round as u8; n * 4]);
            } else {
                round_vecs.push(v);
            }
        }
        drop(round_vecs);
    }
    total.wrapping_add(keep.iter().map(|v| v.len() as i32).sum::<i32>())
}

/// Frame-shaped bench: 1024 entities integrated per frame, mirroring
/// guest/bench/bench.c operation for operation so checksums match.
fn bench(frames: i32) -> i32 {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Ent {
        origin: [f32; 3],
        velocity: [f32; 3],
        health: i32,
        next_think: i32,
    }
    let mut ents: Vec<Ent> = Vec::with_capacity(1024);
    for i in 0..1024 {
        ents.push(Ent {
            origin: [i as f32, (i % 64) as f32, 0.0],
            velocity: [0.5, -0.25, 1.0],
            health: 100,
            next_think: i % 10,
        });
    }
    let dt = 0.05f32;
    let mut checksum = 0i32;
    for frame in 0..frames {
        for e in ents.iter_mut() {
            e.velocity[2] -= 800.0 * dt * 0.01;
            e.origin[0] += e.velocity[0] * dt;
            e.origin[1] += e.velocity[1] * dt;
            e.origin[2] += e.velocity[2] * dt;
            if e.origin[2] < 0.0 {
                e.origin[2] = 0.0;
                e.velocity[2] = -e.velocity[2] * 0.5;
            }
            if frame >= e.next_think {
                e.health -= 1;
                e.next_think = frame + 10;
                if e.health <= 0 {
                    e.health = 100;
                }
            }
            checksum = checksum.wrapping_add(e.health);
            if e.origin[2] == 0.0 {
                checksum = checksum.wrapping_add(1);
            }
        }
    }
    checksum
}

fn convert_i64_f32(args: &[i32; 13]) -> i32 {
    // f32.convert_i64_s/u table: exact values, ties to even at the
    // 24-bit mantissa boundary, sticky-bit cases, mantissa overflow
    // rounding up to a power of two, and the i64/u64 extremes.
    // Expected bits are the correctly rounded f32 for each input.
    // Inputs are xored with args[1] (zero in the check) so the
    // compiler cannot constant-fold the conversions away; the
    // census must show both opcodes.
    let mask = args[1] as u64;
    const UNSIGNED: &[(u64, u32)] = &[
        (0, 0x0000_0000),
        (1, 0x3f80_0000),
        (0x00ff_ffff, 0x4b7f_ffff), // 2^24 - 1, exact
        (0x0100_0000, 0x4b80_0000), // 2^24, exact
        (0x0100_0001, 0x4b80_0000), // tie, rounds to even (down)
        (0x0100_0002, 0x4b80_0001),
        (0x0100_0003, 0x4b80_0002), // tie, rounds to even (up)
        (0x0100_0005, 0x4b80_0002), // tie, rounds to even (down)
        (123_456_789, 0x4ceb_79a3),
        (0xffff_ffff, 0x4f80_0000), // rounds up to 2^32
        (0x1_0000_0000, 0x4f80_0000),
        (0x0100_0001_0001, 0x5380_0001), // sticky bits below round bit
        (0x7fff_ffff_ffff_ffff, 0x5f00_0000), // i64::MAX as u64 -> 2^63
        (0x8000_0000_0000_0000, 0x5f00_0000),
        (0xffff_ffff_ffff_ffff, 0x5f80_0000), // u64::MAX -> 2^64
        (0xdead_beef_cafe_babe, 0x5f5e_adbf),
        (0xffff_ff80_0000_0000, 0x5f80_0000), // mantissa overflow carry
        (0xffff_ff00_0000_0000, 0x5f7f_ffff), // just below the carry
        (0xc000_0040_0000_3039, 0x5f40_0000),
    ];
    const SIGNED: &[(i64, u32)] = &[
        (-1, 0xbf80_0000),
        (-0x0100_0001, 0xcb80_0000), // tie to even, negative
        (-0x0100_0003, 0xcb80_0002),
        (-123_456_789, 0xcceb_79a3),
        (i64::MIN, 0xdf00_0000), // magnitude 2^63
        (i64::MAX, 0x5f00_0000),
        (-6_148_914_691_236_517_205, 0xdeaa_aaab),
    ];
    let mut ok = 0i32;
    for (value, bits) in UNSIGNED {
        if ((*value ^ mask) as f32).to_bits() == *bits {
            ok += 1;
        }
    }
    for (value, bits) in SIGNED {
        if ((*value ^ mask as i64) as f32).to_bits() == *bits {
            ok += 1;
        }
    }
    // Float formatting end to end, including a converted u64.
    let text = format!(
        "fmt {:.2} {:.1} {:.2} conv {}/{}\n",
        1.5f32,
        -2.25f32,
        (123_456_789u64 ^ mask) as f32,
        ok,
        UNSIGNED.len() + SIGNED.len()
    );
    print(&text);
    ok
}

fn handle(game: &mut Game, args: &[i32; 13]) -> i32 {
    match args[0] {
        0 => {
            // GAME_INIT
            game.rng = Rng::new(args[2]);
            print("probe: init\n");
            111
        }
        8 => {
            // GAME_RUN_FRAME: usercmd round trip plus a frame tick.
            let mut cmd = UserCmd::default();
            unsafe { trap_GetUsercmd(0, &mut cmd) };
            game.frame += 1;
            game.score = game
                .score
                .wrapping_add(cmd.forwardmove as i32 + game.rng.below(10) as i32);
            cmd.server_time + game.frame * 1000 + game.score
        }
        100 => panic!("deliberate probe panic"),
        101 => formatting_hashing_map(game),
        108 => {
            // Regression: i64 load hi word. Two live 20-byte allocations
            // plus padded formatting; a translator bug that read the lo
            // word as the hi load address zeroed bytes 4..8 of the first
            // allocation and every padded format string.
            let a: Vec<u8> = Vec::from(&b"padding-content-here"[..]);
            let b: Vec<u8> = Vec::from(&b"padding-content-here"[..]);
            let sa: i32 = a.iter().map(|x| *x as i32).sum();
            let sb: i32 = b.iter().map(|x| *x as i32).sum();
            let padded = format!("{:03}", 7);
            sa * 10000 + sb + padded.len() as i32
        }
        102 => big_structs(game),
        103 => math_sweep(game),
        104 => recurse(48, 0),
        105 => {
            let before = game.score;
            let nested_result = unsafe { trap_ProbeReenter() };
            // Outer state must be intact after the nested activation.
            before * 10000 + nested_result + game.frame
        }
        106 => bench(args[1]),
        107 => allocator_stress(),
        109 => convert_i64_f32(args),
        _ => -1,
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| qvm_runtime::dispatch(args, &STATE, init, handle, nested));
