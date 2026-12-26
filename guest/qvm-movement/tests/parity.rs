//! Prediction parity: the same usercmd sequences and initial
//! playerState through the game-trap adapter and the cgame-trap
//! adapter, over stub trap families backed by one AABB world.
//! Outputs must be bit-identical after every command. The stub
//! world is the push-cube room (floor, walls at +-256, ceiling)
//! plus a cube brush entity and a platform, all axis-aligned boxes
//! swept with the slab method, the same shape as the guest check
//! runner sink. This pins adapter equivalence and core
//! determinism; it does not pin engine trace semantics, which the
//! in-engine push-cube verification covers for the game side.

use qvm_movement::cgame_adapter::{CgameTraps, CgameWorld, ClipEntity};
use qvm_movement::game_adapter::{GameTraps, GameWorld};
use qvm_movement::{
    angle2short, math, pmove, short2angle, update_view_angles, MoveConfig, PlayerState, Pmove,
    SlideHit, Trace, Trig, UserCmd, Vec3, World, CONTENTS_SOLID, ENTITYNUM_NONE, ENTITYNUM_WORLD,
    MASK_PLAYERSOLID,
};
use std::sync::Mutex;

// Host stub for the shared sqrt trap symbol the movement crate
// declares (see qvm_movement::math). Hardware sqrt, IEEE exact,
// same result the engine trap returns.
#[no_mangle]
pub extern "C" fn __qvm_sqrt(x: f32) -> f32 {
    x.sqrt()
}

// --------------------------------------------------------- stub world

#[derive(Clone, Copy)]
struct Box3 {
    entity: i32,
    contents: i32,
    mins: Vec3,
    maxs: Vec3,
}

const CUBE_ENTITY: i32 = 64;
const CUBE_MODEL: i32 = 1;
const CUBE_HALF: f32 = 32.0;

struct StubState {
    cube_center: Vec3,
}

static STUB: Mutex<StubState> = Mutex::new(StubState {
    cube_center: [0.0, 0.0, 32.0],
});

// Tests share the stub world static; serialize them.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn reset_stub() {
    STUB.lock().unwrap().cube_center = [0.0, 0.0, 32.0];
}

fn world_boxes() -> Vec<Box3> {
    let w = ENTITYNUM_WORLD;
    let s = CONTENTS_SOLID;
    vec![
        Box3 {
            entity: w,
            contents: s,
            mins: [-272.0, -272.0, -16.0],
            maxs: [272.0, 272.0, 0.0],
        },
        Box3 {
            entity: w,
            contents: s,
            mins: [-272.0, -272.0, 256.0],
            maxs: [272.0, 272.0, 272.0],
        },
        Box3 {
            entity: w,
            contents: s,
            mins: [256.0, -272.0, -16.0],
            maxs: [272.0, 272.0, 272.0],
        },
        Box3 {
            entity: w,
            contents: s,
            mins: [-272.0, -272.0, -16.0],
            maxs: [-256.0, 272.0, 272.0],
        },
        Box3 {
            entity: w,
            contents: s,
            mins: [-272.0, 256.0, -16.0],
            maxs: [272.0, 272.0, 272.0],
        },
        Box3 {
            entity: w,
            contents: s,
            mins: [-272.0, -272.0, -16.0],
            maxs: [272.0, -256.0, 272.0],
        },
        // Platform, top at z=24.
        Box3 {
            entity: w,
            contents: s,
            mins: [80.0, -64.0, 0.0],
            maxs: [160.0, 64.0, 24.0],
        },
    ]
}

fn cube_box() -> Box3 {
    let c = STUB.lock().unwrap().cube_center;
    Box3 {
        entity: CUBE_ENTITY,
        contents: -1,
        mins: [c[0] - CUBE_HALF, c[1] - CUBE_HALF, c[2] - CUBE_HALF],
        maxs: [c[0] + CUBE_HALF, c[1] + CUBE_HALF, c[2] + CUBE_HALF],
    }
}

fn sweep(
    boxes: &[Box3],
    start: Vec3,
    mins: Vec3,
    maxs: Vec3,
    end: Vec3,
    pass: i32,
    mask: i32,
) -> Trace {
    let mut best = Trace {
        fraction: 1.0,
        endpos: end,
        entity_num: ENTITYNUM_NONE,
        ..Trace::default()
    };
    for b in boxes {
        if b.entity == pass || b.contents & mask == 0 {
            continue;
        }
        let lo = [
            b.mins[0] - maxs[0],
            b.mins[1] - maxs[1],
            b.mins[2] - maxs[2],
        ];
        let hi = [
            b.maxs[0] - mins[0],
            b.maxs[1] - mins[1],
            b.maxs[2] - mins[2],
        ];
        if (0..3).all(|i| start[i] > lo[i] && start[i] < hi[i]) {
            if best.startsolid == 0 {
                best.startsolid = 1;
                best.allsolid = 1;
                best.fraction = 0.0;
                best.endpos = start;
                best.entity_num = b.entity;
                best.contents = b.contents;
            }
            continue;
        }
        if best.startsolid != 0 {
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
                    std::mem::swap(&mut t0, &mut t1);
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
        if hit && axis != usize::MAX && tmin >= 0.0 && tmin < best.fraction {
            best.fraction = tmin;
            best.entity_num = b.entity;
            best.contents = b.contents;
            best.plane.normal = [0.0; 3];
            best.plane.normal[axis] = sign;
            best.endpos = [
                start[0] + tmin * (end[0] - start[0]),
                start[1] + tmin * (end[1] - start[1]),
                start[2] + tmin * (end[2] - start[2]),
            ];
        }
    }
    best
}

fn point_in_boxes(boxes: &[Box3], point: Vec3, pass: i32) -> i32 {
    let mut contents = 0;
    for b in boxes {
        if b.entity == pass {
            continue;
        }
        if (0..3).all(|i| point[i] >= b.mins[i] && point[i] <= b.maxs[i]) {
            contents |= b.contents;
        }
    }
    contents
}

unsafe fn read3(p: *const f32) -> Vec3 {
    [*p, *p.add(1), *p.add(2)]
}

// Game-family stub traps.
unsafe extern "C" fn stub_game_trace(
    results: *mut Trace,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    pass: i32,
    mask: i32,
) {
    let mut boxes = world_boxes();
    boxes.push(cube_box());
    *results = sweep(
        &boxes,
        read3(start),
        read3(mins),
        read3(maxs),
        read3(end),
        pass,
        mask,
    );
}

unsafe extern "C" fn stub_game_point_contents(point: *const f32, pass: i32) -> i32 {
    let mut boxes = world_boxes();
    boxes.push(cube_box());
    point_in_boxes(&boxes, read3(point), pass)
}

unsafe extern "C" fn stub_snap(v: *mut f32) {
    for i in 0..3 {
        *v.add(i) = (*v.add(i)).round();
    }
}

// Cgame-family stub traps: model 0 is the world boxes, model 1 is
// the cube brush in local space, transformed by origin (angles are
// always zero in these tests).
unsafe extern "C" fn stub_cgame_box_trace(
    results: *mut Trace,
    start: *const f32,
    end: *const f32,
    mins: *const f32,
    maxs: *const f32,
    model: i32,
    mask: i32,
) {
    let boxes = if model == 0 {
        world_boxes()
    } else if model == CUBE_MODEL {
        vec![Box3 {
            entity: ENTITYNUM_WORLD,
            contents: -1,
            mins: [-CUBE_HALF; 3],
            maxs: [CUBE_HALF; 3],
        }]
    } else {
        Vec::new()
    };
    *results = sweep(
        &boxes,
        read3(start),
        read3(mins),
        read3(maxs),
        read3(end),
        -1,
        mask,
    );
}

unsafe extern "C" fn stub_cgame_transformed_box_trace(
    results: *mut Trace,
    start: *const f32,
    end: *const f32,
    mins: *const f32,
    maxs: *const f32,
    model: i32,
    mask: i32,
    origin: *const f32,
    angles: *const f32,
) {
    assert_eq!(read3(angles), [0.0; 3]);
    if model != CUBE_MODEL {
        *results = Trace {
            fraction: 1.0,
            endpos: read3(end),
            ..Trace::default()
        };
        return;
    }
    let o = read3(origin);
    let boxes = vec![Box3 {
        entity: ENTITYNUM_WORLD,
        contents: -1,
        mins: [o[0] - CUBE_HALF, o[1] - CUBE_HALF, o[2] - CUBE_HALF],
        maxs: [o[0] + CUBE_HALF, o[1] + CUBE_HALF, o[2] + CUBE_HALF],
    }];
    *results = sweep(
        &boxes,
        read3(start),
        read3(mins),
        read3(maxs),
        read3(end),
        -1,
        mask,
    );
}

unsafe extern "C" fn stub_cgame_point_contents(point: *const f32, model: i32) -> i32 {
    if model == 0 {
        point_in_boxes(&world_boxes(), read3(point), -1)
    } else {
        0
    }
}

unsafe extern "C" fn stub_cgame_transformed_point_contents(
    point: *const f32,
    model: i32,
    origin: *const f32,
    angles: *const f32,
) -> i32 {
    assert_eq!(read3(angles), [0.0; 3]);
    if model != CUBE_MODEL {
        return 0;
    }
    let o = read3(origin);
    let boxes = vec![Box3 {
        entity: CUBE_ENTITY,
        contents: -1,
        mins: [o[0] - CUBE_HALF, o[1] - CUBE_HALF, o[2] - CUBE_HALF],
        maxs: [o[0] + CUBE_HALF, o[1] + CUBE_HALF, o[2] + CUBE_HALF],
    }];
    point_in_boxes(&boxes, read3(point), -1)
}

fn game_world() -> GameWorld {
    GameWorld {
        traps: GameTraps {
            trace: stub_game_trace,
            point_contents: stub_game_point_contents,
            snap_vector: stub_snap,
        },
    }
}

fn cgame_world() -> CgameWorld<'static> {
    // The cube as a snapshot would describe it: brush model 1 at
    // its authored origin, contents all bits (SOLID_BMODEL entity).
    static ENTITIES: &[ClipEntity] = &[ClipEntity {
        entity_num: CUBE_ENTITY,
        model: CUBE_MODEL,
        origin: [0.0, 0.0, 32.0],
        angles: [0.0; 3],
        contents: -1,
    }];
    CgameWorld {
        traps: CgameTraps {
            box_trace: stub_cgame_box_trace,
            transformed_box_trace: stub_cgame_transformed_box_trace,
            point_contents: stub_cgame_point_contents,
            transformed_point_contents: stub_cgame_transformed_point_contents,
            snap_vector: stub_snap,
        },
        entities: ENTITIES,
    }
}

// ------------------------------------------------------------ driving

fn initial_ps(origin: Vec3, ground: i32) -> PlayerState {
    PlayerState {
        command_time: 1000,
        origin,
        ground_entity_num: ground,
        gravity: 800,
        speed: 320,
        viewheight: 26,
        ..PlayerState::default()
    }
}

struct CmdSpec {
    dt_ms: i32,
    forward: i8,
    right: i8,
    up: i8,
    yaw_deg: f32,
}

fn build_cmds(specs: &[CmdSpec]) -> Vec<UserCmd> {
    let mut time = 1000;
    specs
        .iter()
        .map(|s| {
            time += s.dt_ms;
            UserCmd {
                server_time: time,
                angles: [0, angle2short(s.yaw_deg), 0],
                forwardmove: s.forward,
                rightmove: s.right,
                upmove: s.up,
                ..UserCmd::default()
            }
        })
        .collect()
}

fn repeat(n: usize, dt_ms: i32, forward: i8, right: i8, up: i8, yaw_deg: f32) -> Vec<CmdSpec> {
    (0..n)
        .map(|_| CmdSpec {
            dt_ms,
            forward,
            right,
            up,
            yaw_deg,
        })
        .collect()
}

fn run<W: World, T: Trig + Copy>(
    world: &mut W,
    trig: T,
    ps: &mut PlayerState,
    cmds: &[UserCmd],
    mut after_each: impl FnMut(&PlayerState),
) {
    for cmd in cmds {
        update_view_angles(ps, cmd);
        let mut pm = Pmove {
            ps,
            cmd: *cmd,
            tracemask: MASK_PLAYERSOLID,
            pass_entity_num: 0,
            config: MoveConfig::PUSHCUBE,
            trig,
            world,
        };
        pmove(&mut pm);
        after_each(pm.ps);
    }
}

fn ulp_diff(a: f32, b: f32) -> i64 {
    fn ordered(x: f32) -> i64 {
        let bits = x.to_bits() as i32;
        if bits < 0 {
            (i32::MIN as i64) - bits as i64
        } else {
            bits as i64
        }
    }
    (ordered(a) - ordered(b)).abs()
}

fn assert_ps_bit_equal(a: &PlayerState, b: &PlayerState, label: &str, cmd_index: usize) {
    for i in 0..3 {
        assert_eq!(
            a.origin[i].to_bits(),
            b.origin[i].to_bits(),
            "{label} cmd {cmd_index} origin[{i}]: {} vs {}",
            a.origin[i],
            b.origin[i]
        );
        assert_eq!(
            a.velocity[i].to_bits(),
            b.velocity[i].to_bits(),
            "{label} cmd {cmd_index} velocity[{i}]: {} vs {}",
            a.velocity[i],
            b.velocity[i]
        );
        assert_eq!(
            a.viewangles[i].to_bits(),
            b.viewangles[i].to_bits(),
            "{label} cmd {cmd_index} viewangles[{i}]"
        );
    }
    assert_eq!(
        a.ground_entity_num, b.ground_entity_num,
        "{label} cmd {cmd_index} ground"
    );
    assert_eq!(
        a.command_time, b.command_time,
        "{label} cmd {cmd_index} command_time"
    );
}

fn parity_run(label: &str, start: PlayerState, cmds: &[UserCmd]) -> PlayerState {
    reset_stub();
    let mut ps_game = start;
    let mut game_states = Vec::new();
    run(
        &mut game_world(),
        qvm_movement::PolynomialTrig,
        &mut ps_game,
        cmds,
        |ps| game_states.push(*ps),
    );

    reset_stub();
    let mut ps_cgame = start;
    let mut index = 0;
    let mut max_ulp = 0i64;
    run(
        &mut cgame_world(),
        qvm_movement::PolynomialTrig,
        &mut ps_cgame,
        cmds,
        |ps| {
            assert_ps_bit_equal(&game_states[index], ps, label, index);
            for i in 0..3 {
                max_ulp = max_ulp.max(ulp_diff(game_states[index].origin[i], ps.origin[i]));
                max_ulp = max_ulp.max(ulp_diff(game_states[index].velocity[i], ps.velocity[i]));
            }
            index += 1;
        },
    );

    println!(
        "parity {label}: {} cmds bit-exact, max ulp diff {max_ulp}, final origin {:?} velocity {:?} ground {}",
        cmds.len(),
        ps_game.origin,
        ps_game.velocity,
        ps_game.ground_entity_num
    );
    ps_game
}

#[test]
fn prediction_parity_game_vs_cgame_adapters() {
    let _guard = TEST_LOCK.lock().unwrap();
    let mut total = 0usize;

    // A: spawn fall, run east, clip against the cube (no push hook
    // on either side; pushing is ledgered separately below).
    let cmds = build_cmds(&repeat(200, 50, 127, 0, 0, 0.0));
    total += cmds.len();
    let end = parity_run(
        "forward-into-cube",
        initial_ps([-160.0, 0.0, 33.0], ENTITYNUM_NONE),
        &cmds,
    );
    assert_eq!(end.origin, [-47.0, 0.0, 24.0]);
    assert_eq!(end.ground_entity_num, ENTITYNUM_WORLD);
    println!("fixture checksum {:#010x}", ps_checksum(&end));

    // B: strafe and turn phases at mixed command rates.
    let mut specs = Vec::new();
    specs.extend(repeat(40, 16, 127, 0, 0, 0.0));
    specs.extend(repeat(40, 16, 0, 127, 0, 0.0));
    specs.extend(repeat(40, 33, 127, 0, 0, 45.0));
    specs.extend(repeat(40, 7, 127, 127, 0, -30.0));
    specs.extend(repeat(40, 100, -127, 0, 0, 90.0));
    specs.extend(repeat(40, 20, 0, -127, 0, 180.0));
    let cmds = build_cmds(&specs);
    total += cmds.len();
    parity_run(
        "strafe-turn-mixed-rates",
        initial_ps([-160.0, 0.0, 24.0], ENTITYNUM_WORLD),
        &cmds,
    );

    // C: jumps and air control.
    let mut specs = Vec::new();
    specs.extend(repeat(10, 20, 127, 0, 0, 0.0));
    specs.extend(repeat(1, 20, 127, 0, 127, 0.0));
    specs.extend(repeat(60, 20, 127, 64, 0, 10.0));
    specs.extend(repeat(1, 20, 127, 0, 127, 10.0));
    specs.extend(repeat(60, 16, 0, 127, 0, -45.0));
    specs.extend(repeat(30, 50, -64, -64, 0, 135.0));
    let cmds = build_cmds(&specs);
    total += cmds.len();
    parity_run(
        "jump-air-control",
        initial_ps([-200.0, -100.0, 24.0], ENTITYNUM_WORLD),
        &cmds,
    );

    // D: diagonal into the corner, wall slide, back out.
    let mut specs = Vec::new();
    specs.extend(repeat(100, 33, 127, 0, 0, 45.0));
    specs.extend(repeat(50, 33, 127, 127, 0, 45.0));
    specs.extend(repeat(50, 33, -127, 0, 0, 45.0));
    let cmds = build_cmds(&specs);
    total += cmds.len();
    parity_run(
        "corner-slide",
        initial_ps([180.0, 180.0, 24.0], ENTITYNUM_WORLD),
        &cmds,
    );

    // E: fall onto the platform, walk off its edge, fall to floor.
    let mut specs = Vec::new();
    specs.extend(repeat(80, 20, 0, 0, 0, 0.0));
    specs.extend(repeat(80, 20, 127, 0, 0, 180.0));
    let cmds = build_cmds(&specs);
    total += cmds.len();
    let end = parity_run(
        "platform-fall",
        initial_ps([120.0, 0.0, 200.0], ENTITYNUM_NONE),
        &cmds,
    );
    assert_eq!(end.origin[2], 24.0);

    // F: fall onto the cube top (ground entity is the cube on both
    // sides), walk off, fall to the floor.
    let mut specs = Vec::new();
    specs.extend(repeat(60, 20, 0, 0, 0, 0.0));
    specs.extend(repeat(80, 20, 127, 0, 0, 0.0));
    let cmds = build_cmds(&specs);
    total += cmds.len();
    parity_run(
        "cube-top",
        initial_ps([0.0, 0.0, 160.0], ENTITYNUM_NONE),
        &cmds,
    );

    // G: msec edges: 1 ms, 0 ms (no move), 250 ms (capped at 100).
    let specs = vec![
        CmdSpec {
            dt_ms: 1,
            forward: 127,
            right: 0,
            up: 0,
            yaw_deg: 0.0,
        },
        CmdSpec {
            dt_ms: 0,
            forward: 127,
            right: 0,
            up: 0,
            yaw_deg: 0.0,
        },
        CmdSpec {
            dt_ms: 250,
            forward: 127,
            right: 0,
            up: 0,
            yaw_deg: 0.0,
        },
        CmdSpec {
            dt_ms: 2,
            forward: 127,
            right: 0,
            up: 127,
            yaw_deg: 0.0,
        },
    ];
    let cmds = build_cmds(&specs);
    total += cmds.len();
    parity_run(
        "msec-edges",
        initial_ps([-160.0, 0.0, 24.0], ENTITYNUM_WORLD),
        &cmds,
    );

    println!("parity total: {total} cmds across 7 sequences, all bit-exact");
}

fn ps_checksum(ps: &PlayerState) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    let mut mix = |word: u32| {
        hash ^= word;
        hash = hash.wrapping_mul(0x0100_0193);
    };
    for i in 0..3 {
        mix(ps.origin[i].to_bits());
    }
    for i in 0..3 {
        mix(ps.velocity[i].to_bits());
    }
    mix(ps.ground_entity_num as u32);
    mix(ps.command_time as u32);
    hash
}

#[test]
fn point_contents_and_snap_parity() {
    let _guard = TEST_LOCK.lock().unwrap();
    reset_stub();
    let mut game = game_world();
    let mut cgame = cgame_world();
    for (point, expected) in [
        ([0.0, 0.0, -8.0], CONTENTS_SOLID),
        ([0.0, 0.0, 32.0], -1),
        ([-160.0, 0.0, 24.0], 0),
        ([120.0, 0.0, 12.0], CONTENTS_SOLID),
    ] {
        assert_eq!(game.point_contents(point, 0), expected, "game {point:?}");
        assert_eq!(cgame.point_contents(point, 0), expected, "cgame {point:?}");
    }
    let mut a = [1.4, -2.6, 3.5];
    let mut b = a;
    game.snap_vector(&mut a);
    cgame.snap_vector(&mut b);
    assert_eq!(a, b);
    println!("point-contents and snap-vector parity: ok");
}

/// The push hook is game policy. With it, the game side shoves the
/// cube and advances further than prediction, which clips. This
/// test pins that the divergence exists and is the hook's doing,
/// so core parity above is not silently covering it.
#[test]
fn slide_hit_hook_diverges_from_prediction_by_design() {
    let _guard = TEST_LOCK.lock().unwrap();
    struct PushWorld {
        inner: GameWorld,
    }
    impl World for PushWorld {
        fn trace(&mut self, s: Vec3, mins: Vec3, maxs: Vec3, e: Vec3, p: i32, m: i32) -> Trace {
            self.inner.trace(s, mins, maxs, e, p, m)
        }
        fn slide_hit(&mut self, entity_num: i32, remaining: &mut Vec3) -> SlideHit {
            if entity_num == CUBE_ENTITY && remaining[0] > 0.001 {
                // Shove the cube by half the remaining x motion and
                // let the player follow by the same fraction, the
                // shape of TryPushCube with a partial move.
                STUB.lock().unwrap().cube_center[0] += remaining[0] * 0.5;
                *remaining = qvm_movement::vec::scale(*remaining, 0.5);
                SlideHit::Consumed
            } else {
                SlideHit::Clip
            }
        }
    }

    let cmds = build_cmds(&repeat(200, 50, 127, 0, 0, 0.0));

    reset_stub();
    let mut ps_pred = initial_ps([-160.0, 0.0, 33.0], ENTITYNUM_NONE);
    run(
        &mut cgame_world(),
        qvm_movement::PolynomialTrig,
        &mut ps_pred,
        &cmds,
        |_| {},
    );

    reset_stub();
    let mut ps_game = initial_ps([-160.0, 0.0, 33.0], ENTITYNUM_NONE);
    let mut world = PushWorld {
        inner: game_world(),
    };
    run(
        &mut world,
        qvm_movement::PolynomialTrig,
        &mut ps_game,
        &cmds,
        |_| {},
    );
    let cube_x = STUB.lock().unwrap().cube_center[0];

    println!(
        "push hook: game origin {:?} cube_center_x {cube_x}, prediction origin {:?}",
        ps_game.origin, ps_pred.origin
    );
    assert!(cube_x > 0.0, "cube should have been shoved east");
    assert!(ps_game.origin[0] > ps_pred.origin[0] + 1.0);
}

// ------------------------------------------------------------- trig

fn load_sintable() -> [f32; 1024] {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../engine/code/game/bg_lib.c"
    );
    let text = std::fs::read_to_string(path).expect("read bg_lib.c");
    let start =
        text.find("float sintable[1024] = {").expect("sintable") + "float sintable[1024] = {".len();
    let end = text[start..].find("};").expect("sintable end") + start;
    let values: Vec<f32> = text[start..end]
        .split(',')
        .filter_map(|tok| tok.trim().parse::<f32>().ok())
        .collect();
    assert_eq!(values.len(), 1024, "sintable entry count");
    let mut table = [0.0f32; 1024];
    table.copy_from_slice(&values);
    table
}

/// bg_lib sin/cos exactly as written: double math, truncating
/// index into a 1024-entry quarter-wave table, no interpolation.
fn bg_sin(table: &[f32; 1024], x: f32) -> f32 {
    let index = (1024.0 * x as f64 / (std::f64::consts::PI * 0.5)) as i32;
    let quad = (index >> 10) & 3;
    let index = (index & 1023) as usize;
    match quad {
        0 => table[index],
        1 => table[1023 - index],
        2 => -table[index],
        _ => -table[1023 - index],
    }
}

fn bg_cos(table: &[f32; 1024], x: f32) -> f32 {
    let index = (1024.0 * x as f64 / (std::f64::consts::PI * 0.5)) as i32;
    let quad = (index >> 10) & 3;
    let index = (index & 1023) as usize;
    match quad {
        3 => table[index],
        0 => table[1023 - index],
        1 => -table[index],
        _ => -table[1023 - index],
    }
}

#[derive(Clone, Copy)]
struct BgTableTrig {
    table: [f32; 1024],
}

impl Trig for BgTableTrig {
    fn sin(&self, x: f32) -> f32 {
        bg_sin(&self.table, x)
    }
    fn cos(&self, x: f32) -> f32 {
        bg_cos(&self.table, x)
    }
}

#[test]
fn trig_divergence_polynomial_vs_bg_table() {
    let _guard = TEST_LOCK.lock().unwrap();
    let table = load_sintable();

    // Sweep every yaw a usercmd can carry: viewangles come from
    // short2angle over the full 16-bit circle, then the movement
    // code converts degrees to radians in f32.
    let mut max_sin = 0.0f32;
    let mut max_cos = 0.0f32;
    let mut mean_sin = 0.0f64;
    let mut max_ulp = 0i64;
    let mut exact = 0usize;
    let mut poly_true_err = 0.0f64;
    let mut bg_true_err = 0.0f64;
    for k in 0..65536i32 {
        let yaw = short2angle(k);
        let angle = yaw * (std::f32::consts::TAU / 360.0);
        let (ps, pc) = (math::sinf(angle), math::cosf(angle));
        let (bs, bc) = (bg_sin(&table, angle), bg_cos(&table, angle));
        max_sin = max_sin.max((ps - bs).abs());
        max_cos = max_cos.max((pc - bc).abs());
        mean_sin += (ps - bs).abs() as f64;
        max_ulp = max_ulp.max(ulp_diff(ps, bs)).max(ulp_diff(pc, bc));
        if ps.to_bits() == bs.to_bits() {
            exact += 1;
        }
        poly_true_err = poly_true_err.max((ps as f64 - (angle as f64).sin()).abs());
        bg_true_err = bg_true_err.max((bs as f64 - (angle as f64).sin()).abs());
    }
    mean_sin /= 65536.0;
    println!(
        "trig sweep 65536 yaws: max |poly-bg| sin {max_sin:.6} cos {max_cos:.6}, mean sin {mean_sin:.6}, max ulp {max_ulp}, exact sin {exact}/65536"
    );
    println!(
        "trig vs true sine: polynomial max err {poly_true_err:.3e}, bg table max err {bg_true_err:.3e}"
    );
    // Bounds are sanity rails, not a decision: the table step is
    // about 1.53e-3 in angle, so divergence near that scale is the
    // quantization, not polynomial error.
    assert!(max_sin < 0.002 && max_cos < 0.002);
    // Measured polynomial error is about 1.6e-4 (7th-degree Taylor
    // remainder at pi/2), not the 2e-6 the runtime docs claim.
    // That discrepancy is flagged in the crate ledger; changing
    // the polynomial is the open trig decision, not this test.
    assert!(poly_true_err < 2e-4);

    // End to end: same commands, same world, only the trig source
    // swapped. This is the divergence a C cgame (bg table) would
    // have predicting a Rust game (polynomial), or the reverse.
    let mut specs = Vec::new();
    specs.extend(repeat(40, 16, 127, 0, 0, 0.0));
    specs.extend(repeat(40, 33, 127, 0, 0, 45.0));
    specs.extend(repeat(40, 7, 127, 127, 0, -30.0));
    specs.extend(repeat(1, 20, 127, 0, 127, 10.0));
    specs.extend(repeat(60, 20, 127, 64, 0, 10.0));
    specs.extend(repeat(40, 100, -127, 0, 0, 90.0));
    let cmds = build_cmds(&specs);
    let start = initial_ps([-160.0, 0.0, 24.0], ENTITYNUM_WORLD);

    reset_stub();
    let mut ps_poly = start;
    let mut poly_states = Vec::new();
    run(
        &mut game_world(),
        qvm_movement::PolynomialTrig,
        &mut ps_poly,
        &cmds,
        |ps| poly_states.push(*ps),
    );

    reset_stub();
    let mut ps_bg = start;
    let mut max_origin_div = 0.0f32;
    let mut index = 0;
    run(
        &mut game_world(),
        BgTableTrig { table },
        &mut ps_bg,
        &cmds,
        |ps| {
            for i in 0..3 {
                max_origin_div =
                    max_origin_div.max((poly_states[index].origin[i] - ps.origin[i]).abs());
            }
            index += 1;
        },
    );
    println!(
        "trig end-to-end {} cmds: max origin divergence {max_origin_div:.6} units, final poly {:?} bg {:?}",
        cmds.len(),
        ps_poly.origin,
        ps_bg.origin
    );
    assert!(max_origin_div < 1.0);
}
