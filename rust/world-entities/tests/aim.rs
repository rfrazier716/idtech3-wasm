//! The jump-pad apex solver.
//!
//! Oracle: `oracle_aim_at_target` transcribes the arithmetic of
//! `AimAtTarget` in `engine/code/game/g_trigger.c` in f32 (QVM), with
//! `sqrt` as the leaf `sqrt` (the engine trap's correctly rounded
//! result) and `VectorNormalize` transcribed from
//! `engine/code/qcommon/q_math.c`.

mod common;

use world_entities::{AimFault, Trajectory, TrajectoryKind, aim_at_apex};

type Vec3 = [f32; 3];

fn oracle_vector_normalize(v: &mut Vec3) -> f32 {
    let mut length = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if length != 0.0 {
        let ilength = 1.0 / deterministic_math::sqrt(length);
        length *= ilength;
        v[0] *= ilength;
        v[1] *= ilength;
        v[2] *= ilength;
    }
    length
}

/// AimAtTarget's arithmetic, given the pad origin and target origin it
/// reads from the entities.
fn oracle_aim_at_target(origin: Vec3, target: Vec3, gravity: f32) -> Vec3 {
    let height = target[2] - origin[2];
    let time = deterministic_math::sqrt(height / (0.5 * gravity));
    let mut origin2 = [
        target[0] - origin[0],
        target[1] - origin[1],
        target[2] - origin[2],
    ];
    origin2[2] = 0.0;
    let dist = oracle_vector_normalize(&mut origin2);
    let forward = dist / time;
    origin2 = [
        origin2[0] * forward,
        origin2[1] * forward,
        origin2[2] * forward,
    ];
    origin2[2] = time * gravity;
    origin2
}

fn bits(v: Vec3) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}

#[test]
fn matches_aim_at_target_bits() {
    let mut state = 0xa1a_u64;
    for _ in 0..20_000 {
        let start = [
            (common::lcg(&mut state) % 20001) as f32 - 10000.0,
            (common::lcg(&mut state) % 20001) as f32 - 10000.0,
            (common::lcg(&mut state) % 2001) as f32 - 1000.0,
        ];
        let apex = [
            start[0] + (common::lcg(&mut state) % 4001) as f32 - 2000.0,
            start[1] + (common::lcg(&mut state) % 4001) as f32 - 2000.0,
            start[2] + 1.0 + (common::lcg(&mut state) % 2000) as f32,
        ];
        let gravity = [800.0, 400.0, 1600.0, 1.0, 123.5][(common::lcg(&mut state) % 5) as usize];
        let got = aim_at_apex(start, apex, gravity).unwrap();
        assert_eq!(bits(got), bits(oracle_aim_at_target(start, apex, gravity)));
    }
}

#[test]
fn launch_peaks_at_apex() {
    let start = [0.0, 0.0, 0.0];
    let apex = [0.0, 512.0, 384.0];
    let velocity = aim_at_apex(start, apex, 800.0).unwrap();
    let trajectory = Trajectory {
        kind: TrajectoryKind::Gravity {
            accel: [0.0, 0.0, -800.0],
        },
        time_ms: 0,
        duration_ms: 0,
        base: start,
        delta: velocity,
    };
    // Apex time from the solver's own formula.
    let time = deterministic_math::sqrt(384.0 / (0.5 * 800.0));
    let at_ms = (time * 1000.0) as i32;
    let pos = trajectory.position_at(at_ms);
    let vel = trajectory.velocity_at(at_ms);
    assert!((pos[0] - apex[0]).abs() < 1.0, "{pos:?}");
    assert!((pos[1] - apex[1]).abs() < 1.0, "{pos:?}");
    assert!((pos[2] - apex[2]).abs() < 1.0, "{pos:?}");
    assert!(vel[2].abs() < 1.0, "{vel:?}");
}

#[test]
fn apex_straight_above_is_vertical() {
    let got = aim_at_apex([10.0, 20.0, 30.0], [10.0, 20.0, 430.0], 800.0).unwrap();
    assert_eq!(got[0].to_bits(), 0.0f32.to_bits());
    assert_eq!(got[1].to_bits(), 0.0f32.to_bits());
    let time = deterministic_math::sqrt(400.0 / (0.5 * 800.0));
    assert_eq!(got[2].to_bits(), (time * 800.0).to_bits());
}

#[test]
fn apex_not_above_is_rejected() {
    assert_eq!(
        aim_at_apex([0.0; 3], [100.0, 0.0, 0.0], 800.0),
        Err(AimFault::ApexNotAbove)
    );
    assert_eq!(
        aim_at_apex([0.0, 0.0, 100.0], [100.0, 0.0, 50.0], 800.0),
        Err(AimFault::ApexNotAbove)
    );
}

#[test]
fn bad_gravity_is_rejected() {
    for gravity in [0.0, -800.0, f32::NAN, f32::INFINITY, -0.0] {
        assert_eq!(
            aim_at_apex([0.0; 3], [0.0, 0.0, 100.0], gravity),
            Err(AimFault::BadGravity),
            "{gravity}"
        );
    }
}

#[test]
fn non_finite_inputs_are_rejected() {
    for (start, apex) in [
        ([f32::NAN, 0.0, 0.0], [0.0, 0.0, 100.0]),
        ([0.0; 3], [f32::INFINITY, 0.0, 100.0]),
        ([0.0; 3], [0.0, 0.0, f32::NAN]),
        // Finite inputs, overflowing height and result.
        ([0.0, 0.0, -3.0e38], [0.0, 0.0, 3.0e38]),
        // Finite inputs, horizontal distance overflows in normalize.
        ([-3.0e38, 0.0, 0.0], [3.0e38, 0.0, 100.0]),
        // Height so small against gravity that time underflows to 0.
        ([0.0; 3], [100.0, 0.0, 1e-45]),
    ] {
        assert_eq!(
            aim_at_apex(start, apex, 800.0),
            Err(AimFault::NonFinite),
            "{start:?} {apex:?}"
        );
    }
}
