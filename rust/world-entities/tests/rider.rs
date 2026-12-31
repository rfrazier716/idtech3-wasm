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
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill 5a: zero angle_delta: rotation_offset is exactly zero, yaw 0, both applies give origin + translation"]
fn pure_translation_moves_rider_by_translation() {}

#[test]
#[ignore = "fill 5a: 90 degree yaw about a pivot: rider at +x of pivot goes to +y within the leaf bound; yaw_deg 90"]
fn yaw_turn_orbits_rider_about_pivot() {}

#[test]
#[ignore = "fill 5a: seeded pivots, moves, angle deltas, riders: apply_sequential with the post-move pivot is bit-identical to oracle_server_push"]
fn server_order_matches_g_mover_bits() {}

#[test]
#[ignore = "fill 5a: same sweep: apply_combined with the pre-move pivot is bit-identical to oracle_client_adjust"]
fn client_order_matches_cg_ents_bits() {}

#[test]
#[ignore = "fill 5a: find (seeded search) a case where apply_sequential and apply_combined differ in bits; both match their own oracle"]
fn orders_can_differ_and_are_documented() {}

#[test]
#[ignore = "fill 5a: pitch and roll deltas move a rider above the pivot as the oracle does"]
fn pitch_and_roll_rotate_too() {}

#[test]
#[ignore = "fill 5a: NaN or inf in any input gives non-finite lanes, never a panic"]
fn non_finite_inputs_propagate() {}
