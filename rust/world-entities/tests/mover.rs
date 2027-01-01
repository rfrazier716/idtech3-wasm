//! Mover state machines.
//!
//! Oracles in this file transcribe `engine/code/game/g_mover.c`:
//! `oracle_init_mover` (duration), `oracle_door_pos2` (`SP_func_door`),
//! `oracle_set_mover_state`, `oracle_use_binary_mover`,
//! `oracle_reached_binary_mover` with the `G_RunThink` think-time rule
//! (`engine/code/game/g_main.c`), `oracle_reached_train` with
//! `Think_BeginMoving`, and the `SP_func_rotating`, `SP_func_bobbing`
//! and `SP_func_pendulum` trajectory setup, all f32 (QVM). A scripted
//! tick driver runs the C model and the crate side by side and compares
//! trajectories (as `sync::Trajectory`) and arrivals every tick.
//!
//! Transcription notes: the oracle keeps the C field names and
//! expression order. Where stock leaves `trDelta` stale on a
//! stationary trajectory, the crate's `sync::Trajectory` carries zero
//! (a Stationary ignores delta); comparisons map that one field.
//! Sounds, targets and area portals are the game's and are not
//! modeled; arrivals stand in for `reached`.

mod common;

use world_entities::{
    Activation, Arrival, BinaryMover, BinaryMoverState, Bobber, MoverChannel, Pendulum, RotateAxis,
    Rotator, TrainLeg, TrainMover, Trajectory, TrajectoryKind,
};

type Vec3 = [f32; 3];

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn length(v: Vec3) -> f32 {
    deterministic_math::length(v)
}
fn bits(v: Vec3) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}
fn assert_traj_eq(a: &Trajectory, b: &Trajectory) {
    assert_eq!(a.kind, b.kind);
    assert_eq!(a.time_ms, b.time_ms);
    assert_eq!(a.duration_ms, b.duration_ms);
    assert_eq!(bits(a.base), bits(b.base));
    assert_eq!(bits(a.delta), bits(b.delta));
}

/// The C mover fields the state machine touches (`gentity_t` subset).
#[derive(Clone, Copy, Debug)]
struct OracleMover {
    pos1: Vec3,
    pos2: Vec3,
    speed: f32,
    wait: i32,
    mover_state: i32, // MOVER_POS1 0, POS2 1, 1TO2 2, 2TO1 3
    tr_type: i32, // TR_STATIONARY 0, TR_LINEAR_STOP 3 (bg_public order is the game's; only equality matters here)
    tr_time: i32,
    tr_duration: i32,
    tr_base: Vec3,
    tr_delta: Vec3,
    nextthink: i32,
    think_return: bool,
}

const POS1: i32 = 0;
const POS2: i32 = 1;
const M1TO2: i32 = 2;
const M2TO1: i32 = 3;

impl OracleMover {
    /// InitMover's duration half (the rest is spawn bookkeeping).
    fn init(pos1: Vec3, pos2: Vec3, speed: f32, wait: i32) -> Self {
        let mut ent = OracleMover {
            pos1,
            pos2,
            speed,
            wait,
            mover_state: POS1,
            tr_type: 0,
            tr_time: 0,
            tr_duration: 0,
            tr_base: pos1,
            tr_delta: [0.0; 3],
            nextthink: 0,
            think_return: false,
        };
        oracle_init_mover(&mut ent);
        ent
    }
    fn trajectory(&self) -> Trajectory {
        Trajectory {
            kind: if self.tr_type == 0 {
                TrajectoryKind::Stationary
            } else {
                TrajectoryKind::LinearStop
            },
            time_ms: self.tr_time,
            duration_ms: self.tr_duration,
            base: self.tr_base,
            // Stationary delta is stale in C and zero in the crate.
            delta: if self.tr_type == 0 {
                [0.0; 3]
            } else {
                self.tr_delta
            },
        }
    }
    fn state(&self) -> BinaryMoverState {
        match self.mover_state {
            POS1 => BinaryMoverState::Pos1,
            POS2 => BinaryMoverState::Pos2,
            M1TO2 => BinaryMoverState::Moving1To2,
            _ => BinaryMoverState::Moving2To1,
        }
    }
}

fn oracle_init_mover(ent: &mut OracleMover) {
    // VectorSubtract(pos2, pos1, move); distance = VectorLength(move);
    // if (!speed) speed = 100; VectorScale(move, speed, trDelta);
    // trDuration = distance * 1000 / speed; if (<= 0) trDuration = 1.
    let move_v = sub(ent.pos2, ent.pos1);
    let distance = length(move_v);
    if ent.speed == 0.0 {
        ent.speed = 100.0;
    }
    ent.tr_delta = [
        move_v[0] * ent.speed,
        move_v[1] * ent.speed,
        move_v[2] * ent.speed,
    ];
    ent.tr_duration = (distance * 1000.0 / ent.speed) as i32;
    if ent.tr_duration <= 0 {
        ent.tr_duration = 1;
    }
}

fn oracle_door_pos2(pos1: Vec3, movedir: Vec3, mins: Vec3, maxs: Vec3, lip: f32) -> Vec3 {
    // SP_func_door: abs_movedir = fabs(movedir); size = maxs - mins;
    // distance = DotProduct(abs_movedir, size) - lip;
    // VectorMA(pos1, distance, movedir, pos2).
    let abs_movedir = [movedir[0].abs(), movedir[1].abs(), movedir[2].abs()];
    let size = sub(maxs, mins);
    let distance =
        abs_movedir[0] * size[0] + abs_movedir[1] * size[1] + abs_movedir[2] * size[2] - lip;
    [
        pos1[0] + distance * movedir[0],
        pos1[1] + distance * movedir[1],
        pos1[2] + distance * movedir[2],
    ]
}

fn oracle_set_mover_state(ent: &mut OracleMover, mover_state: i32, time: i32) {
    ent.mover_state = mover_state;
    ent.tr_time = time;
    match mover_state {
        POS1 => {
            ent.tr_base = ent.pos1;
            ent.tr_type = 0;
        }
        POS2 => {
            ent.tr_base = ent.pos2;
            ent.tr_type = 0;
        }
        M1TO2 => {
            ent.tr_base = ent.pos1;
            let delta = sub(ent.pos2, ent.pos1);
            let f = 1000.0 / ent.tr_duration as f32;
            ent.tr_delta = [delta[0] * f, delta[1] * f, delta[2] * f];
            ent.tr_type = 3;
        }
        _ => {
            ent.tr_base = ent.pos2;
            let delta = sub(ent.pos1, ent.pos2);
            let f = 1000.0 / ent.tr_duration as f32;
            ent.tr_delta = [delta[0] * f, delta[1] * f, delta[2] * f];
            ent.tr_type = 3;
        }
    }
}

/// Use_BinaryMover (sounds/portals dropped). Returns the MatchTeam
/// (state, time) it issued, if any.
fn oracle_use_binary_mover(ent: &mut OracleMover, level_time: i32) -> Option<(i32, i32)> {
    if ent.mover_state == POS1 {
        oracle_set_mover_state(ent, M1TO2, level_time + 50);
        return Some((M1TO2, level_time + 50));
    }
    if ent.mover_state == POS2 {
        ent.nextthink = level_time + ent.wait;
        ent.think_return = true;
        return None;
    }
    if ent.mover_state == M2TO1 {
        let total = ent.tr_duration;
        let mut partial = level_time - ent.tr_time;
        if partial > total {
            partial = total;
        }
        oracle_set_mover_state(ent, M1TO2, level_time - (total - partial));
        return Some((M1TO2, level_time - (total - partial)));
    }
    if ent.mover_state == M1TO2 {
        let total = ent.tr_duration;
        let mut partial = level_time - ent.tr_time;
        if partial > total {
            partial = total;
        }
        oracle_set_mover_state(ent, M2TO1, level_time - (total - partial));
        return Some((M2TO1, level_time - (total - partial)));
    }
    None
}

/// Reached_BinaryMover (sounds/targets/portals dropped).
fn oracle_reached_binary_mover(ent: &mut OracleMover, level_time: i32) -> Arrival {
    if ent.mover_state == M1TO2 {
        oracle_set_mover_state(ent, POS2, level_time);
        ent.think_return = true;
        ent.nextthink = level_time + ent.wait;
        Arrival::Pos2
    } else {
        oracle_set_mover_state(ent, POS1, level_time);
        Arrival::Pos1
    }
}

/// One G_RunMover tick for a lone mover: G_MoverTeam's reached check
/// (only on a successful push), then G_RunThink.
fn oracle_step(ent: &mut OracleMover, level_time: i32, team_moved: bool) -> Option<Arrival> {
    let mut arrival = None;
    if team_moved && ent.tr_type == 3 && level_time >= ent.tr_time.wrapping_add(ent.tr_duration) {
        arrival = Some(oracle_reached_binary_mover(ent, level_time));
    }
    // G_RunThink: thinktime <= 0 never runs; future never runs.
    let thinktime = ent.nextthink;
    if thinktime > 0 && thinktime <= level_time {
        ent.nextthink = 0;
        if ent.think_return {
            // ReturnToPos1: MatchTeam(MOVER_2TO1, level.time).
            oracle_set_mover_state(ent, M2TO1, level_time);
        }
    }
    arrival
}

fn door() -> (BinaryMover, OracleMover) {
    let pos1 = [0.0, 0.0, 0.0];
    let pos2 = [0.0, 56.0, 0.0];
    (
        BinaryMover::new(MoverChannel::Origin, pos1, pos2, 200.0, 2000),
        OracleMover::init(pos1, pos2, 200.0, 2000),
    )
}

#[test]
fn duration_matches_init_mover() {
    for (pos1, pos2, speed) in [
        ([0.0; 3], [100.0, 0.0, 0.0], 100.0),
        ([0.0; 3], [100.0, 0.0, 0.0], 0.0), // speed 0 counts as 100
        ([0.0; 3], [0.001, 0.0, 0.0], 100.0), // tiny distance -> 1
        ([0.0; 3], [0.0; 3], 100.0),        // zero distance -> 1
        ([0.0; 3], [1.0e9, 0.0, 0.0], 1.0), // huge
        ([0.0; 3], [100.0, 0.0, 0.0], -50.0), // negative speed -> 1
        ([0.0; 3], [100.0, 0.0, 0.0], f32::NAN),
        ([10.0, -20.0, 30.0], [-40.0, 50.0, -60.0], 333.0),
        ([0.0; 3], [3.0, 4.0, 0.0], 7.0),
    ] {
        let oracle = OracleMover::init(pos1, pos2, speed, 0);
        assert_eq!(
            BinaryMover::duration_for(pos1, pos2, speed),
            oracle.tr_duration,
            "pos1 {pos1:?} pos2 {pos2:?} speed {speed}"
        );
    }
}

#[test]
fn door_pos2_matches_sp_func_door() {
    let mut state = 0x2095_u64;
    for _ in 0..2000 {
        let v = |state: &mut u64, scale: f32| {
            [
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
            ]
        };
        let pos1 = v(&mut state, 4.0);
        let movedir = v(&mut state, 0.01);
        let mins = v(&mut state, 1.0);
        let maxs = v(&mut state, 1.0);
        let lip = (common::lcg(&mut state) % 3201) as f32 / 100.0;
        assert_eq!(
            bits(BinaryMover::door_pos2(pos1, movedir, mins, maxs, lip)),
            bits(oracle_door_pos2(pos1, movedir, mins, maxs, lip))
        );
    }
}

#[test]
fn set_state_trajectories_match() {
    let (mut mover, mut oracle) = door();
    for (state, code) in [
        (BinaryMoverState::Pos1, POS1),
        (BinaryMoverState::Moving1To2, M1TO2),
        (BinaryMoverState::Pos2, POS2),
        (BinaryMoverState::Moving2To1, M2TO1),
    ] {
        for time in [0, 50, 12345, -500] {
            let update = mover.set_state(state, time);
            oracle_set_mover_state(&mut oracle, code, time);
            assert_eq!(update.channel, MoverChannel::Origin);
            assert_traj_eq(&update.trajectory, &oracle.trajectory());
            assert_traj_eq(&mover.trajectory(), &oracle.trajectory());
        }
    }
}

#[test]
fn open_wait_close_cycle() {
    let (mut mover, mut oracle) = door();
    assert_eq!(mover.duration_ms, 280);
    match mover.activate(1000) {
        Activation::Move {
            state,
            at_ms,
            update,
        } => {
            assert_eq!(state, BinaryMoverState::Moving1To2);
            assert_eq!(at_ms, 1050);
            assert_traj_eq(&update.trajectory, &{
                oracle_use_binary_mover(&mut oracle, 1000);
                oracle.trajectory()
            });
        }
        other => panic!("expected Move, got {other:?}"),
    }
    // Arrives at start + duration, only with a successful push.
    assert_eq!(mover.step(1329, true).arrival, None);
    assert_eq!(oracle_step(&mut oracle, 1329, true), None);
    let step = mover.step(1330, true);
    assert_eq!(step.arrival, Some(Arrival::Pos2));
    assert_eq!(oracle_step(&mut oracle, 1330, true), Some(Arrival::Pos2));
    assert_traj_eq(&step.update.unwrap().trajectory, &oracle.trajectory());
    assert_eq!(mover.return_at_ms, Some(3330));
    // Returns at arrival + wait.
    assert_eq!(mover.step(3329, true).update, None);
    assert_eq!(oracle_step(&mut oracle, 3329, true), None);
    let step = mover.step(3330, true);
    assert_eq!(step.arrival, None);
    assert_eq!(oracle_step(&mut oracle, 3330, true), None);
    assert_traj_eq(&step.update.unwrap().trajectory, &oracle.trajectory());
    assert_eq!(mover.state, BinaryMoverState::Moving2To1);
    // Arrives Pos1 one duration later.
    let step = mover.step(3610, true);
    assert_eq!(step.arrival, Some(Arrival::Pos1));
    assert_eq!(oracle_step(&mut oracle, 3610, true), Some(Arrival::Pos1));
    assert_traj_eq(&step.update.unwrap().trajectory, &oracle.trajectory());
}

#[test]
fn arrival_needs_a_successful_push() {
    let (mut mover, mut oracle) = door();
    mover.activate(1000);
    oracle_use_binary_mover(&mut oracle, 1000);
    assert!(mover.has_arrived(2000));
    let step = mover.step(2000, false);
    assert_eq!(step.arrival, None);
    assert_eq!(step.update, None);
    assert_eq!(mover.state, BinaryMoverState::Moving1To2);
    assert_eq!(oracle_step(&mut oracle, 2000, false), None);
    // Next successful tick arrives.
    let step = mover.step(2050, true);
    assert_eq!(step.arrival, Some(Arrival::Pos2));
    assert_eq!(oracle_step(&mut oracle, 2050, true), Some(Arrival::Pos2));
    assert_traj_eq(&step.update.unwrap().trajectory, &oracle.trajectory());
}

#[test]
fn reverse_part_way_matches_use_binary_mover() {
    for activate_at in [1000, 1050, 1100, 1200, 1329, 1330, 2000] {
        let (mut mover, mut oracle) = door();
        mover.activate(1000);
        oracle_use_binary_mover(&mut oracle, 1000);
        // Reverse while 1to2.
        match mover.activate(activate_at) {
            Activation::Move {
                state,
                at_ms,
                update,
            } => {
                let (code, oracle_at) = oracle_use_binary_mover(&mut oracle, activate_at).unwrap();
                assert_eq!(state, BinaryMoverState::Moving2To1);
                assert_eq!(code, M2TO1);
                assert_eq!(at_ms, oracle_at, "activate at {activate_at}");
                assert_traj_eq(&update.trajectory, &oracle.trajectory());
            }
            other => panic!("expected Move, got {other:?}"),
        }
        // And back while 2to1.
        let back_at = activate_at + 70;
        match mover.activate(back_at) {
            Activation::Move {
                state,
                at_ms,
                update,
            } => {
                let (code, oracle_at) = oracle_use_binary_mover(&mut oracle, back_at).unwrap();
                assert_eq!(state, BinaryMoverState::Moving1To2);
                assert_eq!(code, M1TO2);
                assert_eq!(at_ms, oracle_at);
                assert_traj_eq(&update.trajectory, &oracle.trajectory());
            }
            other => panic!("expected Move, got {other:?}"),
        }
    }
}

#[test]
fn activate_at_pos2_holds_open() {
    let (mut mover, mut oracle) = door();
    mover.activate(1000);
    oracle_use_binary_mover(&mut oracle, 1000);
    mover.step(1330, true);
    oracle_step(&mut oracle, 1330, true);
    assert_eq!(mover.return_at_ms, Some(3330));
    // Use at Pos2 pushes the return to now + wait.
    match mover.activate(3000) {
        Activation::HoldOpen { return_at_ms } => assert_eq!(return_at_ms, Some(5000)),
        other => panic!("expected HoldOpen, got {other:?}"),
    }
    oracle_use_binary_mover(&mut oracle, 3000);
    assert_eq!(oracle.nextthink, 5000);
    assert_eq!(mover.step(4999, true).update, None);
    assert!(mover.step(5000, true).update.is_some());
    // A return at or before time 0 is cancelled by the think rule.
    let mut early = BinaryMover::new(
        MoverChannel::Origin,
        [0.0; 3],
        [0.0, 56.0, 0.0],
        200.0,
        -5000,
    );
    early.set_state(BinaryMoverState::Pos2, -6000);
    match early.activate(1000) {
        Activation::HoldOpen { return_at_ms } => assert_eq!(return_at_ms, None),
        other => panic!("expected HoldOpen, got {other:?}"),
    }
    assert_eq!(early.step(100000, true).update, None);
    assert_eq!(early.state, BinaryMoverState::Pos2);
}

#[test]
fn zero_and_negative_wait() {
    for wait in [0, -1, -200] {
        let pos1 = [0.0; 3];
        let pos2 = [0.0, 56.0, 0.0];
        let mut mover = BinaryMover::new(MoverChannel::Origin, pos1, pos2, 200.0, wait);
        let mut oracle = OracleMover::init(pos1, pos2, 200.0, wait);
        mover.activate(1000);
        oracle_use_binary_mover(&mut oracle, 1000);
        // Arrival and the due return land in the same step; the update
        // is the 2to1 trajectory.
        let step = mover.step(1330, true);
        assert_eq!(step.arrival, Some(Arrival::Pos2), "wait {wait}");
        assert_eq!(oracle_step(&mut oracle, 1330, true), Some(Arrival::Pos2));
        assert_eq!(mover.state, BinaryMoverState::Moving2To1, "wait {wait}");
        assert_traj_eq(&step.update.unwrap().trajectory, &oracle.trajectory());
    }
    // Wait that lands the return at exactly 0: never runs.
    let mut mover = BinaryMover::new(
        MoverChannel::Origin,
        [0.0; 3],
        [0.0, 56.0, 0.0],
        200.0,
        -280,
    );
    mover.activate(-330);
    let step = mover.step(0, true);
    assert_eq!(step.arrival, Some(Arrival::Pos2));
    assert_eq!(mover.state, BinaryMoverState::Pos2);
    assert_eq!(mover.step(100000, true).update, None);
}

#[test]
fn team_members_follow_the_leader() {
    // MatchTeam: every member SetMoverState(state, time), each with
    // its own duration.
    let (mut leader, mut oracle_leader) = door();
    let mut member = BinaryMover::new(
        MoverChannel::Origin,
        [64.0, 0.0, 0.0],
        [64.0, -56.0, 0.0],
        100.0,
        2000,
    );
    let mut oracle_member = OracleMover::init([64.0, 0.0, 0.0], [64.0, -56.0, 0.0], 100.0, 2000);
    assert_ne!(leader.duration_ms, member.duration_ms);
    match leader.activate(1000) {
        Activation::Move { state, at_ms, .. } => {
            let (code, oracle_at) = oracle_use_binary_mover(&mut oracle_leader, 1000).unwrap();
            assert_eq!(at_ms, oracle_at);
            let update = member.set_state(state, at_ms);
            oracle_set_mover_state(&mut oracle_member, code, oracle_at);
            assert_traj_eq(&update.trajectory, &oracle_member.trajectory());
        }
        other => panic!("expected Move, got {other:?}"),
    }
}

#[test]
fn rotating_door_on_angles_channel() {
    let pos1 = [0.0, 0.0, 0.0];
    let pos2 = [0.0, 90.0, 0.0];
    let mut mover = BinaryMover::new(MoverChannel::Angles, pos1, pos2, 90.0, 1000);
    let mut oracle = OracleMover::init(pos1, pos2, 90.0, 1000);
    assert_eq!(mover.duration_ms, 1000);
    match mover.activate(0) {
        Activation::Move { update, .. } => {
            assert_eq!(update.channel, MoverChannel::Angles);
            oracle_use_binary_mover(&mut oracle, 0);
            assert_traj_eq(&update.trajectory, &oracle.trajectory());
        }
        other => panic!("expected Move, got {other:?}"),
    }
    let step = mover.step(1050, true);
    assert_eq!(step.arrival, Some(Arrival::Pos2));
    assert_eq!(step.update.unwrap().channel, MoverChannel::Angles);
}

#[test]
fn scripted_door_matches_c_model_tick_by_tick() {
    let (mut mover, mut oracle) = door();
    // Use at ticks 5, 40 (reverse), 41 (reverse back), 150 (hold or
    // reopen); blocked pushes (team_moved false) on ticks 60..70.
    for tick in 0..200 {
        let now = 1000 + tick * 50;
        if [5, 40, 41, 150].contains(&tick) {
            mover.activate(now);
            oracle_use_binary_mover(&mut oracle, now);
            assert_eq!(mover.state, oracle.state(), "tick {tick} activate");
            assert_traj_eq(&mover.trajectory(), &oracle.trajectory());
        }
        let team_moved = !(60..70).contains(&tick);
        let step = mover.step(now, team_moved);
        let oracle_arrival = oracle_step(&mut oracle, now, team_moved);
        assert_eq!(step.arrival, oracle_arrival, "tick {tick}");
        assert_eq!(mover.state, oracle.state(), "tick {tick}");
        assert_traj_eq(&mover.trajectory(), &oracle.trajectory());
        if let Some(update) = step.update {
            assert_traj_eq(&update.trajectory, &oracle.trajectory());
        }
    }
}

/// Reached_Train oracle: returns (duration, instant, trajectory after
/// SetMoverState, waiting).
fn oracle_reached_train(
    ent: &mut OracleMover,
    from: Vec3,
    to: Vec3,
    corner_speed: f32,
    corner_wait_ms: i32,
    level_time: i32,
) -> (i32, bool) {
    ent.pos1 = from;
    ent.pos2 = to;
    let mut speed = if corner_speed != 0.0 {
        corner_speed
    } else {
        ent.speed
    };
    if speed < 1.0 {
        speed = 1.0;
    }
    let move_v = sub(ent.pos2, ent.pos1);
    let length = length(move_v);
    ent.tr_duration = (length * 1000.0 / speed) as i32;
    let instant = ent.tr_duration < 1;
    if instant {
        ent.tr_duration = 1;
    }
    oracle_set_mover_state(ent, M1TO2, level_time);
    if corner_wait_ms != 0 {
        ent.nextthink = level_time + corner_wait_ms;
        ent.think_return = false;
        ent.tr_type = 0; // TR_STATIONARY while waiting
    }
    (ent.tr_duration, instant)
}

#[test]
fn train_legs_match_reached_train() {
    // Corner speed wins; train speed otherwise; speed < 1 clamps.
    for (train_speed, corner_speed, from, to) in [
        (120.0, 240.0, [256.0, 0.0, 64.0], [512.0, 0.0, 64.0]),
        (120.0, 0.0, [256.0, 0.0, 64.0], [512.0, 0.0, 64.0]),
        (0.5, 0.0, [0.0; 3], [10.0, 0.0, 0.0]),
        (120.0, 0.25, [0.0; 3], [10.0, 0.0, 0.0]),
        (1.0e9, 0.0, [0.0; 3], [1.0, 0.0, 0.0]), // duration < 1: instant
    ] {
        let mut train = TrainMover::new(from, train_speed);
        let mut oracle = OracleMover::init(from, from, train_speed, 0);
        let (update, instant) = train.start_leg(
            TrainLeg {
                from,
                to,
                speed: corner_speed,
                wait_ms: 0,
            },
            5000,
        );
        let (duration, oracle_instant) =
            oracle_reached_train(&mut oracle, from, to, corner_speed, 0, 5000);
        assert_eq!(train.leg.duration_ms, duration);
        assert_eq!(instant, oracle_instant);
        assert_traj_eq(&update.trajectory, &oracle.trajectory());
    }
    // A corner wait holds stationary, then begins at the due tick.
    let mut train = TrainMover::new([512.0, 256.0, 64.0], 120.0);
    let (update, _) = train.start_leg(
        TrainLeg {
            from: [512.0, 256.0, 64.0],
            to: [256.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 1500,
        },
        10000,
    );
    assert_eq!(update.trajectory.kind, TrajectoryKind::Stationary);
    assert_eq!(bits(update.trajectory.base), bits([512.0, 256.0, 64.0]));
    assert_eq!(train.step(11499, true).update, None);
    let step = train.step(11500, true);
    let begun = step.update.expect("begin moving at due tick");
    assert_eq!(begun.trajectory.kind, TrajectoryKind::LinearStop);
    assert_eq!(begun.trajectory.time_ms, 11500);
    assert_eq!(bits(begun.trajectory.base), bits([512.0, 256.0, 64.0]));
}

#[test]
fn train_runs_a_corner_loop() {
    // The common fixture's corners: a (256,0,64) -> b (512,0,64,
    // speed 240) -> c (512,256,64, wait 1.5) -> a.
    let corners = [
        (TrainLeg {
            from: [256.0, 0.0, 64.0],
            to: [512.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 0,
        }),
        (TrainLeg {
            from: [512.0, 0.0, 64.0],
            to: [512.0, 256.0, 64.0],
            speed: 240.0,
            wait_ms: 0,
        }),
        (TrainLeg {
            from: [512.0, 256.0, 64.0],
            to: [256.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 1500,
        }),
    ];
    let mut train = TrainMover::new(corners[0].from, 120.0);
    let mut oracle = OracleMover::init(corners[0].from, corners[0].from, 120.0, 0);
    let mut leg = 0usize;
    let (update, _) = train.start_leg(corners[leg], 0);
    oracle_reached_train(
        &mut oracle,
        corners[leg].from,
        corners[leg].to,
        corners[leg].speed,
        corners[leg].wait_ms,
        0,
    );
    assert_traj_eq(&update.trajectory, &oracle.trajectory());
    let mut leg_ends = 0;
    for tick in 1..400 {
        let now = tick * 50;
        let step = train.step(now, true);
        // Oracle tick: reached when LinearStop ran out; think begins.
        let mut oracle_arrival = None;
        if oracle.tr_type == 3 && now >= oracle.tr_time.wrapping_add(oracle.tr_duration) {
            oracle_arrival = Some(Arrival::LegEnd);
        } else if oracle.nextthink > 0 && oracle.nextthink <= now {
            oracle.nextthink = 0;
            oracle.tr_time = now;
            oracle.tr_type = 3;
        }
        assert_eq!(step.arrival, oracle_arrival, "tick {tick}");
        if step.arrival == Some(Arrival::LegEnd) {
            leg_ends += 1;
            leg = (leg + 1) % corners.len();
            let (update, _) = train.start_leg(corners[leg], now);
            oracle_reached_train(
                &mut oracle,
                corners[leg].from,
                corners[leg].to,
                corners[leg].speed,
                corners[leg].wait_ms,
                now,
            );
            assert_traj_eq(&update.trajectory, &oracle.trajectory());
        } else if let Some(update) = step.update {
            assert_traj_eq(&update.trajectory, &oracle.trajectory());
        }
    }
    assert!(leg_ends >= 6, "legs completed: {leg_ends}");
}

#[test]
fn rotator_matches_sp_func_rotating() {
    // SP_func_rotating: TR_LINEAR, trDelta[axis] = speed.
    for (axis, lane) in [
        (RotateAxis::Pitch, 0),
        (RotateAxis::Yaw, 1),
        (RotateAxis::Roll, 2),
    ] {
        let rotator = Rotator {
            base_angles: [10.0, 20.0, 30.0],
            axis,
            speed: 90.0,
        };
        let update = rotator.update(1234);
        assert_eq!(update.channel, MoverChannel::Angles);
        assert_eq!(update.trajectory.kind, TrajectoryKind::Linear);
        assert_eq!(update.trajectory.time_ms, 1234);
        assert_eq!(bits(update.trajectory.base), bits([10.0, 20.0, 30.0]));
        let mut delta = [0.0; 3];
        delta[lane] = 90.0;
        assert_eq!(bits(update.trajectory.delta), bits(delta));
    }
}

#[test]
fn bobber_matches_sp_func_bobbing() {
    // SP_func_bobbing: trDuration = speed * 1000 (int), trTime =
    // trDuration * phase (int), TR_SINE, trDelta[axis] = height.
    for (axis, height, period_s, phase) in [
        (2usize, 32.0f32, 4.0f32, 0.0f32),
        (0, 24.0, 3.0, 0.25),
        (1, 16.0, 2.5, 1.0),
        (2, 32.0, 0.0, 0.5),
    ] {
        let bobber = Bobber {
            origin: [1.0, 2.0, 3.0],
            axis,
            height,
            period_s,
            phase,
        };
        let update = bobber.update();
        let duration = (period_s * 1000.0) as i32;
        assert_eq!(update.channel, MoverChannel::Origin);
        assert_eq!(update.trajectory.kind, TrajectoryKind::Sine);
        assert_eq!(update.trajectory.duration_ms, duration);
        assert_eq!(update.trajectory.time_ms, (duration as f32 * phase) as i32);
        let mut delta = [0.0; 3];
        delta[axis] = height;
        assert_eq!(bits(update.trajectory.delta), bits(delta));
        if duration <= 0 {
            // sync treats a non-positive period as stationary.
            assert_eq!(
                bits(update.trajectory.position_at(999999)),
                bits([1.0, 2.0, 3.0])
            );
        }
    }
}

#[test]
fn pendulum_period_and_trajectory_match() {
    // SP_func_pendulum: length = max(fabs(mins[2]), 8);
    // freq = 1 / (M_PI * 2) * sqrt(gravity / (3 * length));
    // trDuration = 1000 / freq.
    for (mins_z, gravity) in [
        (-64.0f32, 800.0f32),
        (-4.0, 800.0),
        (-8.0, 800.0),
        (-256.0, 0.0),
        (32.0, 800.0),
    ] {
        let mut length = mins_z.abs();
        if length < 8.0 {
            length = 8.0;
        }
        let freq = 1.0 / (core::f32::consts::PI * 2.0)
            * deterministic_math::sqrt(gravity / (3.0 * length));
        let oracle = (1000.0 / freq) as i32;
        assert_eq!(
            Pendulum::period_ms(mins_z, gravity),
            oracle,
            "mins_z {mins_z}"
        );
    }
    let pendulum = Pendulum {
        base_angles: [0.0, 90.0, 0.0],
        swing_deg: 40.0,
        phase: 0.25,
        period_ms: Pendulum::period_ms(-64.0, 800.0),
    };
    let update = pendulum.update();
    assert_eq!(update.channel, MoverChannel::Angles);
    assert_eq!(update.trajectory.kind, TrajectoryKind::Sine);
    assert_eq!(update.trajectory.duration_ms, pendulum.period_ms);
    assert_eq!(
        update.trajectory.time_ms,
        (pendulum.period_ms as f32 * 0.25) as i32
    );
    assert_eq!(bits(update.trajectory.delta), bits([0.0, 0.0, 40.0]));
}

#[test]
fn long_running_sine_movers_stay_periodic() {
    // sync reduces Sine elapsed time modulo the period in integer
    // milliseconds, so hours in equals the first period bit for bit.
    let bobber = Bobber {
        origin: [0.0; 3],
        axis: 2,
        height: 24.0,
        period_s: 3.0,
        phase: 0.25,
    };
    let bob = bobber.update().trajectory;
    let pendulum = Pendulum {
        base_angles: [0.0; 3],
        swing_deg: 40.0,
        phase: 0.0,
        period_ms: Pendulum::period_ms(-64.0, 800.0),
    };
    let swing = pendulum.update().trajectory;
    for traj in [bob, swing] {
        for at in [0, 1, 123, 999, traj.duration_ms - 1] {
            let first = traj.position_at(traj.time_ms + at);
            let later = traj.position_at(traj.time_ms + at + traj.duration_ms * 10000);
            assert_eq!(bits(first), bits(later), "at {at}");
        }
    }
}

/// MatchTeam: SetMoverState on the leader and every member, same
/// state and time, each keeping its own duration.
fn oracle_match_team(parts: &mut [OracleMover], mover_state: i32, time: i32) {
    for part in parts {
        oracle_set_mover_state(part, mover_state, time);
    }
}

/// G_RunMover for a two-part team, with G_MoverTeam and G_RunThink
/// inlined: a member never runs this (FL_TEAMMEMBER returns); the
/// team move is skipped while the leader is stationary; on a
/// successful push each part's Reached_BinaryMover runs on its own
/// duration; then only the leader's think (ReturnToPos1, MatchTeam
/// 2TO1) can run. Returns (leader arrival, member arrival).
fn oracle_run_mover_team(
    parts: &mut [OracleMover; 2],
    level_time: i32,
    push_succeeds: bool,
) -> (Option<Arrival>, Option<Arrival>) {
    let mut arrivals = [None, None];
    // if stationary at one of the positions, don't move anything
    // (apos is stationary throughout this fixture).
    if parts[0].tr_type != 0 {
        // G_MoverTeam: reached per part, only if the push succeeded.
        if push_succeeds {
            for (i, part) in parts.iter_mut().enumerate() {
                if part.tr_type == 3 && level_time >= part.tr_time.wrapping_add(part.tr_duration) {
                    arrivals[i] = Some(oracle_reached_binary_mover(part, level_time));
                }
            }
        }
    }
    // G_RunThink(leader) only.
    let thinktime = parts[0].nextthink;
    if thinktime > 0 && thinktime <= level_time {
        parts[0].nextthink = 0;
        if parts[0].think_return {
            // ReturnToPos1.
            oracle_match_team(parts, M2TO1, level_time);
        }
    }
    (arrivals[0], arrivals[1])
}

#[test]
fn unequal_duration_team_matches_g_run_mover() {
    // Leader fast / member slow and leader slow / member fast. The
    // member's wait differs from the leader's and must stay inert:
    // only the leader's return timer runs.
    for (leader_speed, member_speed) in [(200.0f32, 100.0f32), (100.0, 200.0)] {
        let leader_pos = ([0.0, 0.0, 0.0], [0.0, 56.0, 0.0]);
        let member_pos = ([64.0, 0.0, 0.0], [64.0, -56.0, 0.0]);
        let mut leader = BinaryMover::new(
            MoverChannel::Origin,
            leader_pos.0,
            leader_pos.1,
            leader_speed,
            2000,
        );
        let mut member = BinaryMover::new(
            MoverChannel::Origin,
            member_pos.0,
            member_pos.1,
            member_speed,
            500,
        );
        let mut oracle = [
            OracleMover::init(leader_pos.0, leader_pos.1, leader_speed, 2000),
            OracleMover::init(member_pos.0, member_pos.1, member_speed, 500),
        ];
        assert_ne!(leader.duration_ms, member.duration_ms);
        let mut leader_arrivals = Vec::new();
        let mut member_arrivals = Vec::new();
        let mut return_started = None;
        for tick in 0..200 {
            let now = 1000 + tick * 50;
            if tick == 0 || tick == 160 {
                // Use_BinaryMover on the leader; MatchTeam on a Move.
                let oracle_directive = oracle_use_binary_mover(&mut oracle[0], now);
                match leader.activate(now) {
                    Activation::Move { state, at_ms, .. } => {
                        let (code, oracle_at) = oracle_directive.unwrap();
                        assert_eq!(at_ms, oracle_at);
                        member.set_state(state, at_ms);
                        oracle_set_mover_state(&mut oracle[1], code, oracle_at);
                    }
                    Activation::HoldOpen { .. } => assert!(oracle_directive.is_none()),
                }
            }
            // Stock orchestration: push skipped while leader stationary.
            let push_attempted = matches!(
                leader.state,
                BinaryMoverState::Moving1To2 | BinaryMoverState::Moving2To1
            );
            let moved = push_attempted;
            let leader_step = leader.step(now, moved);
            let member_step = if push_attempted {
                member.step_member(now, moved)
            } else {
                Default::default()
            };
            if let Some((state, at_ms)) = leader_step.team_state {
                if return_started.is_none() {
                    return_started = Some(now);
                }
                member.set_state(state, at_ms);
            }
            let (oracle_leader, oracle_member) = oracle_run_mover_team(&mut oracle, now, true);
            assert_eq!(leader_step.arrival, oracle_leader, "tick {tick} leader");
            assert_eq!(member_step.arrival, oracle_member, "tick {tick} member");
            assert_eq!(leader.state, oracle[0].state(), "tick {tick} leader");
            assert_eq!(member.state, oracle[1].state(), "tick {tick} member");
            assert_traj_eq(&leader.trajectory(), &oracle[0].trajectory());
            assert_traj_eq(&member.trajectory(), &oracle[1].trajectory());
            if let Some(arrival) = leader_step.arrival {
                leader_arrivals.push((now, arrival));
            }
            if let Some(arrival) = member_step.arrival {
                member_arrivals.push((now, arrival));
            }
        }
        // The return starts at leader arrival + leader wait, never at
        // member arrival + member wait.
        let leader_pos2 = leader_arrivals
            .iter()
            .find(|(_, a)| *a == Arrival::Pos2)
            .map(|(t, _)| *t)
            .expect("leader arrives pos2");
        assert_eq!(return_started, Some(leader_pos2 + 2000));
        if leader_speed > member_speed {
            // Slow member: team push stops when the leader arrives,
            // so the member never formally arrives at either end
            // before the leader's return / next activation MatchTeam.
            assert!(
                member_arrivals.is_empty(),
                "slow member arrivals {member_arrivals:?}"
            );
        } else {
            // Fast member arrives on its own duration, ahead of the
            // leader, and does not start back on its own wait.
            let member_pos2 = member_arrivals
                .iter()
                .find(|(_, a)| *a == Arrival::Pos2)
                .map(|(t, _)| *t)
                .expect("fast member arrives pos2");
            assert!(member_pos2 < leader_pos2);
            assert_eq!(member.return_at_ms, None);
        }
    }
}

#[test]
fn arrival_deadline_wraps_like_qvm_int() {
    // trTime + trDuration past i32::MAX wraps negative in QVM int
    // arithmetic, so stock's >= sees the mover as already arrived.
    let (mut mover, _) = door();
    mover.set_state(BinaryMoverState::Moving1To2, i32::MAX - 100);
    assert!(mover.has_arrived(i32::MAX - 50));
    let step = mover.step(i32::MAX - 50, true);
    assert_eq!(step.arrival, Some(Arrival::Pos2));
}

#[test]
fn train_negative_corner_wait_begins_same_frame() {
    // Reached_Train sets nextthink = level.time + wait * 1000, then
    // G_RunMover's G_RunThink runs it the same frame when due.
    let mut train = TrainMover::new([0.0; 3], 120.0);
    let (update, _) = train.start_leg(
        TrainLeg {
            from: [0.0; 3],
            to: [256.0, 0.0, 0.0],
            speed: 0.0,
            wait_ms: -500,
        },
        10000,
    );
    assert_eq!(update.trajectory.kind, TrajectoryKind::LinearStop);
    assert_eq!(update.trajectory.time_ms, 10000);
    assert_eq!(train.begin_at_ms, None);
    // A wait landing the think time at or before 0 never runs.
    let mut train = TrainMover::new([0.0; 3], 120.0);
    let (update, _) = train.start_leg(
        TrainLeg {
            from: [0.0; 3],
            to: [256.0, 0.0, 0.0],
            speed: 0.0,
            wait_ms: -20000,
        },
        10000,
    );
    assert_eq!(update.trajectory.kind, TrajectoryKind::Stationary);
    assert_eq!(train.step(100000, true).update, None);
}
