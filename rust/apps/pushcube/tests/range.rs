//! Target range (S3 of #116) over a real server: the range game
//! links through `server::Server`, shots and movement go
//! through the real `trace`/`trace_hits`, and the cgame side
//! reads entity state the way a client receives it, through the
//! netcode entity delta.
//!
//! Proof that game and cgame derive identical boxes is here
//! rather than in `range-shared` because it must cross the
//! module entry points and the wire: the game's linked body
//! against `range_cgame::dummy_boxes` on decoded state, for a
//! client that watched every snapshot and one that first sees
//! the dummy mid-lean.
//!
//! Named scenarios marked `S3 fill` need the executor's fire,
//! damage, and policy bodies; each is the crate-test form of a
//! video beat.
mod common;

use abi::{EntityNum, EntityState, UserCmd, Word};
use common::ServerHost;
use game_api::{GameCall, GameModule, HitBox, Seat, Vec3};
use netcode::{Framing, Reader, Writer, entity};
use range_game::RangeGame;
use range_shared::{
    DummyScript, Feedback, HULL_MAXS, HULL_MINS, MASK_MOVE, MASK_SHOT, PART_CHEST, PART_HEAD,
    PART_LEFT_ARM, Weapon, dummy_pose,
};

const START: i32 = 1000;
const FRAME_MS: i32 = 50;

fn init(host: &mut ServerHost) -> RangeGame {
    let mut game = RangeGame::new();
    game.dispatch(
        host,
        GameCall::Init {
            level_time_ms: START,
            random_seed: 7,
            restart: false,
        },
    )
    .unwrap();
    game
}

fn run_frame(game: &mut RangeGame, host: &mut ServerHost, t: i32) {
    game.dispatch(host, GameCall::RunFrame { level_time_ms: t })
        .unwrap();
}

/// Xorshift32 for seeded scripts.
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() >> 8) as f32 / 16_777_216.0 * (hi - lo)
    }
}

/// `to` as a client holding `from` receives it.
fn over_the_wire(number: usize, from: &EntityState, to: &EntityState) -> EntityState {
    let mut data = vec![0u8; 4096];
    let mut out = Writer {
        data: &mut data,
        framing: Framing::Compressed,
        bit: 0,
        size: 0,
        overflowed: false,
    };
    let n = EntityNum::new(number as i32, 1024).unwrap();
    entity::write(&mut out, n, from, to, true);
    assert!(!out.overflowed);
    let size = out.size;
    let mut input = Reader {
        data: &data[..size],
        framing: Framing::Compressed,
        bit: 0,
        position: 0,
    };
    assert_eq!(input.take(entity::NUMBER_BITS), number as u32);
    let mut state = *from;
    entity::read(&mut input, n, &mut state).unwrap();
    state
}

fn bits(b: &HitBox) -> ([u32; 3], [u32; 4], [u32; 3], i32, u16) {
    (
        b.center.map(f32::to_bits),
        b.rotation.0.map(f32::to_bits),
        b.half.map(f32::to_bits),
        b.contents,
        b.part.0,
    )
}

fn cgame_boxes(state: &EntityState, t: i32) -> Vec<HitBox> {
    let mut out = Vec::new();
    range_cgame::dummy_boxes(state, t, &mut out);
    out
}

#[test]
fn script_words_are_the_wire_fields_the_contract_names() {
    // time, time2, angles2 per the #116 animation-state table.
    let name_of = |word: u8| {
        entity::FIELDS
            .iter()
            .find(|f| f.word == word)
            .map(|f| f.name.to_str().unwrap())
    };
    assert_eq!(name_of(21), Some("time"));
    assert_eq!(name_of(22), Some("time2"));
    assert_eq!(name_of(32), Some("angles2[0]"));
    assert_eq!(name_of(33), Some("angles2[1]"));
    assert_eq!(name_of(34), Some("angles2[2]"));
    let mut state = [Word::default(); 52];
    let script = DummyScript {
        start_ms: 123,
        lean_period_ms: 456,
        lean_amplitude_deg: 1.5,
        base_yaw_deg: 2.5,
        turn_rate_deg_s: 3.5,
    };
    script.write(&mut state);
    assert_eq!(state[21].as_i32(), 123);
    assert_eq!(state[22].as_i32(), 456);
    assert_eq!(state[32].as_f32(), 1.5);
}

#[test]
fn game_and_cgame_derive_identical_boxes_including_first_seen_mid_lean() {
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let mut rng = Rng(0x00c0_ffee);
    let mut dummies = Vec::new();
    for k in 0..8 {
        let script = DummyScript {
            start_ms: START,
            lean_period_ms: [1200, 2000, 3000, 0][k % 4],
            lean_amplitude_deg: rng.range(-40.0, 40.0),
            base_yaw_deg: rng.range(0.0, 360.0),
            turn_rate_deg_s: rng.range(-90.0, 90.0),
        };
        let n = game
            .spawn_dummy(&mut host, [0.0, 96.0 * k as f32, 0.0], script)
            .unwrap();
        dummies.push((n, script));
    }

    // The watcher has every snapshot from spawn on, each a delta
    // from the last. Newcomers appear at frames spread over the
    // lean cycles and receive a full state from the zero
    // baseline, as a first sighting does.
    let zero = [Word::default(); 52];
    let mut watched: Vec<EntityState> = vec![zero; dummies.len()];
    let mut first_seen_checks = 0;
    let mut mid_lean_checks = 0;
    for frame in 1..=120 {
        let t = START + frame * FRAME_MS;
        run_frame(&mut game, &mut host, t);
        for (k, &(n, script)) in dummies.iter().enumerate() {
            let sent = game.world().entities[n].state;
            watched[k] = over_the_wire(n, &watched[k], &sent);
            let linked = &game.world().bodies[n].boxes;
            let from_watch = cgame_boxes(&watched[k], t);
            assert_eq!(
                linked.iter().map(bits).collect::<Vec<_>>(),
                from_watch.iter().map(bits).collect::<Vec<_>>(),
                "dummy {n} at {t}: watcher"
            );
            if (frame as usize + k) % 7 == 0 {
                let newcomer = over_the_wire(n, &zero, &sent);
                assert_eq!(
                    linked.iter().map(bits).collect::<Vec<_>>(),
                    cgame_boxes(&newcomer, t)
                        .iter()
                        .map(bits)
                        .collect::<Vec<_>>(),
                    "dummy {n} at {t}: first seen"
                );
                first_seen_checks += 1;
                if dummy_pose(&script, t).lean_deg.abs() > 10.0 {
                    mid_lean_checks += 1;
                }
            }
        }
    }
    assert!(first_seen_checks > 100);
    assert!(mid_lean_checks > 30, "newcomers met dummies mid-lean");
}

#[test]
fn the_engine_tests_the_boxes_posed_at_link_time() {
    // What was linked is what a shot meets: a point trace at the
    // posed head center reports the head box.
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let script = DummyScript {
        start_ms: START,
        lean_period_ms: 2000,
        lean_amplitude_deg: 35.0,
        base_yaw_deg: 0.0,
        turn_rate_deg_s: 45.0,
    };
    let origin = [256.0, 0.0, 0.0];
    let n = game.spawn_dummy(&mut host, origin, script).unwrap();
    for frame in 1..=40 {
        let t = START + frame * FRAME_MS;
        run_frame(&mut game, &mut host, t);
        let head = game.world().bodies[n].boxes[0];
        assert_eq!(head.part, PART_HEAD);
        let target = add(origin, head.center);
        let start = [target[0] - 200.0, target[1], target[2]];
        let world = game.world().clone();
        let trace = game_api::GameHost::trace(
            &mut host,
            &world,
            start,
            [0.0; 3],
            [0.0; 3],
            target,
            range_shared::ENTITYNUM_NONE,
            MASK_SHOT,
        );
        assert_eq!(trace.entity, n as i32, "t {t}");
        assert!(trace.hit_box.is_some(), "t {t}: a box, not the hull");
    }
}

// ------------------------------------------------------------ movement: hull and crate block, boxes do not

fn connect_player(game: &mut RangeGame, host: &mut ServerHost) -> Seat {
    let seat = Seat::new(0);
    game.dispatch(
        host,
        GameCall::ClientConnect {
            seat,
            first_time: true,
            is_bot: false,
        },
    )
    .unwrap();
    game.dispatch(host, GameCall::ClientBegin { seat }).unwrap();
    seat
}

/// Walk forward along +x for `frames` commands; returns the
/// player's final origin.
fn walk_forward(game: &mut RangeGame, host: &mut ServerHost, seat: Seat, frames: i32) -> Vec3 {
    for f in 1..=frames {
        let t = START + f * FRAME_MS;
        host.cmds.entry(seat.get()).or_default().push_back(UserCmd {
            server_time: t,
            forward: 127,
            ..UserCmd::default()
        });
        game.dispatch(host, GameCall::ClientThink { seat }).unwrap();
        run_frame(game, host, t);
    }
    sdk_types::player_state::origin(&game.world().players[seat.index()])
}

/// A floor for walkers: the brushless map has none, so a wide
/// flat crate stands in. Its top is z = FLOOR_TOP; a standing
/// hull's origin rests at FLOOR_TOP - HULL_MINS[2].
const FLOOR_TOP: f32 = -48.0;
const STAND_Z: f32 = FLOOR_TOP - HULL_MINS[2];

fn floored(host: &mut ServerHost, spawn: Vec3) -> RangeGame {
    let origin = format!("{} {} {}", spawn[0], spawn[1], spawn[2]);
    host.set_entities(&[&[("classname", "info_player_deathmatch"), ("origin", &origin)]]);
    let mut game = init(host);
    game.spawn_crate(host, [256.0, 0.0, FLOOR_TOP - 16.0], [1024.0, 1024.0, 16.0])
        .unwrap();
    game
}

/// Leaning toward its right (-y at yaw 0), 35 degrees, held.
const LEAN_RIGHT: DummyScript = DummyScript {
    start_ms: START,
    lean_period_ms: 0,
    lean_amplitude_deg: -35.0,
    base_yaw_deg: 0.0,
    turn_rate_deg_s: 0.0,
};

#[test]
fn hit_boxes_are_invisible_to_movement_traces() {
    // A movement trace through the leaned head, outside the hull,
    // is clear; a shot trace along the same line is not.
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let origin = [256.0, 0.0, 0.0];
    let n = game.spawn_dummy(&mut host, origin, LEAN_RIGHT).unwrap();
    let head = game.world().bodies[n].boxes[0];
    // A point of the head box past the hull's -y face.
    let reach = range_shared::box_corners(head.center, head.rotation, head.half)
        .iter()
        .map(|c| c[1])
        .fold(f32::MAX, f32::min);
    assert!(
        reach < HULL_MINS[1] - 4.0,
        "head leaned out of the hull: {reach}"
    );
    let head_world = add(origin, [head.center[0], HULL_MINS[1] - 2.0, head.center[2]]);
    let world = game.world().clone();
    let mut probe = |mask| {
        game_api::GameHost::trace(
            &mut host,
            &world,
            [head_world[0] - 64.0, head_world[1], head_world[2]],
            [0.0; 3],
            [0.0; 3],
            [head_world[0] + 64.0, head_world[1], head_world[2]],
            range_shared::ENTITYNUM_NONE,
            mask,
        )
    };
    assert_eq!(probe(MASK_MOVE).fraction, 1.0, "movement passes the head");
    let shot = probe(MASK_SHOT);
    assert!(shot.fraction < 1.0, "a shot meets it");
    assert_eq!(shot.hit_box.map(|b| b.part), Some(PART_HEAD));
}

#[test]
fn movement_blocked_by_hull_not_by_boxes() {
    // Straight at the hull: the walker stops at hull contact.
    let mut host = ServerHost::new();
    let mut game = floored(&mut host, [0.0, 0.0, STAND_Z]);
    game.spawn_dummy(&mut host, [256.0, 0.0, STAND_Z], LEAN_RIGHT)
        .unwrap();
    let seat = connect_player(&mut game, &mut host);
    let end = walk_forward(&mut game, &mut host, seat, 40);
    let hull_face = 256.0 + HULL_MINS[0] - HULL_MAXS[0];
    assert!(
        end[0] <= hull_face + 0.5 && end[0] > hull_face - 4.0,
        "stopped at the hull: x {} vs face {hull_face}",
        end[0]
    );

    // Beside the hull, through the leaned head: the walker's hull
    // (y in [-49, -19]) misses the dummy's hull (y in [-15, 15])
    // but overlaps the head box (y down to about -21). Boxes do
    // not block movement, so it walks on past.
    let mut host = ServerHost::new();
    let mut game = floored(&mut host, [0.0, -34.0, STAND_Z]);
    let n = game
        .spawn_dummy(&mut host, [256.0, 0.0, STAND_Z], LEAN_RIGHT)
        .unwrap();
    let head = game.world().bodies[n].boxes[0];
    let reach = range_shared::box_corners(head.center, head.rotation, head.half)
        .iter()
        .map(|c| c[1])
        .fold(f32::MAX, f32::min);
    assert!(
        reach < -34.0 + HULL_MAXS[1],
        "the head reaches into the lane: {reach}"
    );
    let seat = connect_player(&mut game, &mut host);
    let end = walk_forward(&mut game, &mut host, seat, 40);
    assert!(
        end[0] > 256.0 + 64.0,
        "walked through the boxes: x {}",
        end[0]
    );
}

#[test]
fn movement_blocked_by_crate() {
    let mut host = ServerHost::new();
    let mut game = floored(&mut host, [0.0, 0.0, STAND_Z]);
    game.spawn_crate(
        &mut host,
        [200.0, 0.0, FLOOR_TOP + 24.0],
        [24.0, 24.0, 24.0],
    )
    .unwrap();
    let seat = connect_player(&mut game, &mut host);
    let end = walk_forward(&mut game, &mut host, seat, 40);
    let face = 200.0 - 24.0 - HULL_MAXS[0];
    assert!(
        end[0] <= face + 0.5 && end[0] > face - 4.0,
        "x {} vs face {face}",
        end[0]
    );
}

// ------------------------------------------------------------ shots: the video beats as crate tests

fn aim(from: Vec3, to: Vec3) -> Vec3 {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    [d[0] / len, d[1] / len, d[2] / len]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

const SHOOTER: i32 = 0;

#[test]
fn lean_headshot_around_a_corner() {
    // A pillar (a tall crate) hides the dummy's hull from the
    // shooter; the dummy leans its head out past the pillar's
    // edge; a shot at the head clears the pillar and hits it.
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let origin = [256.0, 0.0, 0.0];
    // Pillar covers y in [-10, 50] in front of the dummy. The
    // head leans to -y (head box reaches y -19), so the line to
    // it passes the pillar's -y edge.
    game.spawn_crate(&mut host, [200.0, 20.0, 0.0], [8.0, 30.0, 64.0])
        .unwrap();
    let n = game
        .spawn_dummy(
            &mut host,
            origin,
            DummyScript {
                start_ms: START,
                lean_amplitude_deg: -35.0,
                ..DummyScript::default()
            },
        )
        .unwrap();
    run_frame(&mut game, &mut host, START + FRAME_MS);
    let head = game.world().bodies[n].boxes[0];
    let target = add(origin, head.center);
    let eye = [0.0, target[1], target[2]];
    let feedback = game.fire(&mut host, SHOOTER, eye, aim(eye, target), Weapon::Rifle);
    assert!(matches!(
        feedback,
        Feedback::Hit { entity, part: Some(PART_HEAD), .. } if entity == n as i32
    ));
    assert_eq!(
        game.dummy_health(n),
        Some(100 - range_game::part_damage(Some(PART_HEAD)))
    );
}

#[test]
fn miss_through_the_empty_hull_corner() {
    // Leaning left empties the hull's upper right corner. A shot
    // through it is inside the hull's bounds and meets nothing.
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let origin = [256.0, 0.0, 0.0];
    let n = game
        .spawn_dummy(
            &mut host,
            origin,
            DummyScript {
                start_ms: START,
                lean_amplitude_deg: 35.0,
                ..DummyScript::default()
            },
        )
        .unwrap();
    run_frame(&mut game, &mut host, START + FRAME_MS);
    let corner = add(origin, [0.0, HULL_MINS[1] + 2.0, HULL_MAXS[2] - 2.0]);
    let eye = [0.0, corner[1], corner[2]];
    assert_eq!(
        game.fire(&mut host, SHOOTER, eye, aim(eye, corner), Weapon::Rifle),
        Feedback::Miss
    );
    assert_eq!(game.dummy_health(n), Some(100));
}

#[test]
fn rail_pierces_two_dummies_rifle_does_not() {
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let upright = DummyScript {
        start_ms: START,
        ..DummyScript::default()
    };
    let a = game
        .spawn_dummy(&mut host, [200.0, 0.0, 0.0], upright)
        .unwrap();
    let b = game
        .spawn_dummy(&mut host, [300.0, 0.0, 0.0], upright)
        .unwrap();
    run_frame(&mut game, &mut host, START + FRAME_MS);
    let eye = [0.0, 0.0, 10.0];
    game.fire(&mut host, SHOOTER, eye, [1.0, 0.0, 0.0], Weapon::Rifle);
    assert_eq!(
        game.dummy_health(a),
        Some(100 - range_game::part_damage(Some(PART_CHEST)))
    );
    assert_eq!(
        game.dummy_health(b),
        Some(100),
        "the rifle stops at the first"
    );
    game.fire(&mut host, SHOOTER, eye, [1.0, 0.0, 0.0], Weapon::Rail);
    let chest = range_game::part_damage(Some(PART_CHEST));
    assert_eq!(game.dummy_health(a), Some(100 - 2 * chest));
    assert_eq!(game.dummy_health(b), Some(100 - chest), "the rail pierced");
}

#[test]
fn crate_hit_and_crates_stop_the_rail() {
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let c = game
        .spawn_crate(&mut host, [150.0, 0.0, 0.0], [16.0, 16.0, 16.0])
        .unwrap();
    let d = game
        .spawn_dummy(
            &mut host,
            [300.0, 0.0, 0.0],
            DummyScript {
                start_ms: START,
                ..DummyScript::default()
            },
        )
        .unwrap();
    run_frame(&mut game, &mut host, START + FRAME_MS);
    let eye = [0.0, 0.0, 0.0];
    assert_eq!(
        game.fire(&mut host, SHOOTER, eye, [1.0, 0.0, 0.0], Weapon::Rail),
        Feedback::Crate { entity: c as i32 }
    );
    assert_eq!(
        game.dummy_health(d),
        Some(100),
        "the crate stopped the rail"
    );
}

#[test]
fn damage_once_per_entity_nearest_part_wins() {
    // A shot from the dummy's left side at chest height crosses
    // the left arm, then the chest, then the right arm: one
    // damage, the arm's.
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let origin = [256.0, 0.0, 0.0];
    let n = game
        .spawn_dummy(
            &mut host,
            origin,
            DummyScript {
                start_ms: START,
                ..DummyScript::default()
            },
        )
        .unwrap();
    run_frame(&mut game, &mut host, START + FRAME_MS);
    let eye = [256.0, 200.0, 9.0];
    let feedback = game.fire(&mut host, SHOOTER, eye, [0.0, -1.0, 0.0], Weapon::Rail);
    assert!(matches!(
        feedback,
        Feedback::Hit {
            part: Some(PART_LEFT_ARM),
            ..
        }
    ));
    assert_eq!(
        game.dummy_health(n),
        Some(100 - range_game::part_damage(Some(PART_LEFT_ARM)))
    );
}

#[test]
fn a_downed_dummy_leaves_the_world_and_stands_back_up() {
    let mut host = ServerHost::new();
    host.set_entities(&[]);
    let mut game = init(&mut host);
    let n = game
        .spawn_dummy(
            &mut host,
            [200.0, 0.0, 0.0],
            DummyScript {
                start_ms: START,
                ..DummyScript::default()
            },
        )
        .unwrap();
    run_frame(&mut game, &mut host, START + FRAME_MS);
    let eye = [0.0, 0.0, 25.0];
    for _ in 0..2 {
        game.fire(&mut host, SHOOTER, eye, [1.0, 0.0, 0.0], Weapon::Rifle);
    }
    assert_eq!(game.dummy_health(n), Some(0), "head shots: 60 + 60 >= 100");
    let t = START + 2 * FRAME_MS;
    run_frame(&mut game, &mut host, t);
    assert_eq!(
        game.fire(&mut host, SHOOTER, eye, [1.0, 0.0, 0.0], Weapon::Rifle),
        Feedback::Miss,
        "a downed dummy is not hit"
    );
    run_frame(&mut game, &mut host, t + range_game::DUMMY_RESPAWN_MS);
    assert_eq!(game.dummy_health(n), Some(100));
    assert!(matches!(
        game.fire(&mut host, SHOOTER, eye, [1.0, 0.0, 0.0], Weapon::Rifle),
        Feedback::Hit { .. }
    ));
}
