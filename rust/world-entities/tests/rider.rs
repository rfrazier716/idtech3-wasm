//! The shared rider transform.
//!
//! Oracles: `oracle_server_push` transcribes the rider arithmetic of
//! `G_TryPushingEntity` (with `G_CreateRotationMatrix`,
//! `G_TransposeMatrix`, `G_RotatePoint`) in
//! `engine/code/game/g_mover.c`; `oracle_client_adjust` transcribes
//! `CG_AdjustPositionForMover` (with its `CG_` copies) in
//! `engine/code/cgame/cg_ents.c`. Both use the leaf `angles_to_axis`
//! for `AngleVectors` (the QVM trap; the leaf is the stock convention),
//! so the comparison is bitwise.

mod common;

use world_entities::mover_rider_delta;

type Vec3 = [f32; 3];

fn dot(x: Vec3, y: Vec3) -> f32 {
    x[0] * y[0] + x[1] * y[1] + x[2] * y[2]
}

/// G_CreateRotationMatrix / CG_CreateRotationMatrix: AngleVectors with
/// the right row inverted. The leaf's axis rows are forward/left/up,
/// which is that matrix already.
fn create_rotation_matrix(angles: Vec3) -> [Vec3; 3] {
    deterministic_math::angles_to_axis(angles)
}

fn transpose_matrix(matrix: [Vec3; 3]) -> [Vec3; 3] {
    let mut transpose = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            transpose[i][j] = matrix[j][i];
        }
    }
    transpose
}

fn rotate_point(point: Vec3, matrix: [Vec3; 3]) -> Vec3 {
    let tvec = point;
    [
        dot(matrix[0], tvec),
        dot(matrix[1], tvec),
        dot(matrix[2], tvec),
    ]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// G_TryPushingEntity's arithmetic: pivot is pusher->r.currentOrigin
/// (after the pusher moved), then origin += move; origin += move2.
fn oracle_server_push(origin: Vec3, pivot: Vec3, move_: Vec3, amove: Vec3) -> Vec3 {
    let transpose = create_rotation_matrix(amove);
    let matrix = transpose_matrix(transpose);
    let org = sub(origin, pivot);
    let org2 = rotate_point(org, matrix);
    let move2 = sub(org2, org);
    let origin = add(origin, move_);
    add(origin, move2)
}

/// CG_AdjustPositionForMover's arithmetic: pivot is oldOrigin, then
/// deltaOrigin += move2; out = in + deltaOrigin.
fn oracle_client_adjust(
    in_: Vec3,
    old_origin: Vec3,
    delta_origin: Vec3,
    delta_angles: Vec3,
) -> Vec3 {
    let transpose = create_rotation_matrix(delta_angles);
    let matrix = transpose_matrix(transpose);
    let org = sub(in_, old_origin);
    let org2 = rotate_point(org, matrix);
    let move2 = sub(org2, org);
    let delta_origin = add(delta_origin, move2);
    add(in_, delta_origin)
}

fn bits(v: Vec3) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}

fn rand_vec(state: &mut u64, scale: f32) -> Vec3 {
    [
        (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
        (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
        (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
    ]
}

#[test]
fn pure_translation_moves_rider_by_translation() {
    let delta = mover_rider_delta(
        [10.0, 20.0, 30.0],
        [1.0, -2.0, 3.0],
        [0.0; 3],
        [40.0, 50.0, 60.0],
    );
    assert_eq!(delta.rotation_offset, [0.0; 3]);
    assert_eq!(delta.yaw_deg, 0.0);
    assert_eq!(
        delta.apply_sequential([40.0, 50.0, 60.0]),
        [41.0, 48.0, 63.0]
    );
    assert_eq!(delta.apply_combined([40.0, 50.0, 60.0]), [41.0, 48.0, 63.0]);
}

#[test]
fn yaw_turn_orbits_rider_about_pivot() {
    // Rider 64 units along +x from the pivot, mover yaws +90: the
    // rider ends up 64 along +y, so the offset is [-64, 64, 0] within
    // the leaf trig bound.
    let delta = mover_rider_delta([0.0; 3], [0.0; 3], [0.0, 90.0, 0.0], [64.0, 0.0, 0.0]);
    assert_eq!(delta.yaw_deg, 90.0);
    assert!((delta.rotation_offset[0] + 64.0).abs() < 1e-4);
    assert!((delta.rotation_offset[1] - 64.0).abs() < 1e-4);
    assert_eq!(delta.rotation_offset[2], 0.0);
}

#[test]
fn server_order_matches_g_mover_bits() {
    let mut state = 0x5e27_u64;
    for _ in 0..20_000 {
        let origin = rand_vec(&mut state, 4.0);
        let pivot = rand_vec(&mut state, 4.0);
        let move_ = rand_vec(&mut state, 0.1);
        let amove = rand_vec(&mut state, 0.9);
        let delta = mover_rider_delta(pivot, move_, amove, origin);
        assert_eq!(
            bits(delta.apply_sequential(origin)),
            bits(oracle_server_push(origin, pivot, move_, amove))
        );
        assert_eq!(delta.translation, move_);
        assert_eq!(delta.yaw_deg.to_bits(), amove[1].to_bits());
    }
}

#[test]
fn client_order_matches_cg_ents_bits() {
    let mut state = 0xc11e_u64;
    for _ in 0..20_000 {
        let in_ = rand_vec(&mut state, 4.0);
        let old_origin = rand_vec(&mut state, 4.0);
        let delta_origin = rand_vec(&mut state, 0.1);
        let delta_angles = rand_vec(&mut state, 0.9);
        let delta = mover_rider_delta(old_origin, delta_origin, delta_angles, in_);
        assert_eq!(
            bits(delta.apply_combined(in_)),
            bits(oracle_client_adjust(
                in_,
                old_origin,
                delta_origin,
                delta_angles
            ))
        );
    }
}

#[test]
fn orders_can_differ_and_are_documented() {
    // Seeded search for a case where the two summation orders give
    // different bits; both must still match their own oracle.
    let mut state = 0xd1ff_u64;
    let mut found = None;
    for _ in 0..200_000 {
        let origin = rand_vec(&mut state, 40.0);
        let pivot = rand_vec(&mut state, 40.0);
        let move_ = rand_vec(&mut state, 1.0);
        let amove = rand_vec(&mut state, 0.9);
        let delta = mover_rider_delta(pivot, move_, amove, origin);
        if bits(delta.apply_sequential(origin)) != bits(delta.apply_combined(origin)) {
            found = Some((origin, pivot, move_, amove, delta));
            break;
        }
    }
    let (origin, pivot, move_, amove, delta) =
        found.expect("summation orders differ somewhere in the sweep");
    assert_eq!(
        bits(delta.apply_sequential(origin)),
        bits(oracle_server_push(origin, pivot, move_, amove))
    );
    assert_eq!(
        bits(delta.apply_combined(origin)),
        bits(oracle_client_adjust(origin, pivot, move_, amove))
    );
}

#[test]
fn pitch_and_roll_rotate_too() {
    let mut state = 0x917c_u64;
    for _ in 0..5_000 {
        let origin = rand_vec(&mut state, 2.0);
        let pivot = rand_vec(&mut state, 2.0);
        // Pitch and roll only, no yaw.
        let amove = [
            (common::lcg(&mut state) % 18001) as f32 / 100.0 - 90.0,
            0.0,
            (common::lcg(&mut state) % 18001) as f32 / 100.0 - 90.0,
        ];
        let delta = mover_rider_delta(pivot, [0.0; 3], amove, origin);
        assert_eq!(
            bits(delta.apply_sequential(origin)),
            bits(oracle_server_push(origin, pivot, [0.0; 3], amove))
        );
        assert_eq!(delta.yaw_deg, 0.0);
    }
    // A rider above the pivot, pitched 90 degrees, moves sideways.
    let delta = mover_rider_delta([0.0; 3], [0.0; 3], [90.0, 0.0, 0.0], [0.0, 0.0, 64.0]);
    assert!(delta.rotation_offset.iter().all(|v| v.is_finite()));
    assert!(delta.rotation_offset[0].abs() > 32.0);
}

#[test]
fn non_finite_inputs_propagate() {
    for (pivot, translation, amove, origin) in [
        ([f32::NAN, 0.0, 0.0], [0.0; 3], [0.0; 3], [0.0; 3]),
        ([0.0; 3], [f32::INFINITY, 0.0, 0.0], [0.0; 3], [0.0; 3]),
        ([0.0; 3], [0.0; 3], [0.0, f32::NAN, 0.0], [1.0, 2.0, 3.0]),
        ([0.0; 3], [0.0; 3], [0.0; 3], [f32::INFINITY, 0.0, 0.0]),
    ] {
        let delta = mover_rider_delta(pivot, translation, amove, origin);
        let out = delta.apply_sequential(origin);
        assert!(out.iter().any(|v| !v.is_finite()), "{out:?}");
        let out = delta.apply_combined(origin);
        assert!(out.iter().any(|v| !v.is_finite()), "{out:?}");
    }
}
