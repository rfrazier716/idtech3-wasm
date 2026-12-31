//! The jump-pad apex solver.
//!
//! Oracle: `oracle_aim_at_target` transcribes the arithmetic of
//! `AimAtTarget` in `engine/code/game/g_trigger.c` in f32 (QVM), with
//! `sqrt` as the leaf `sqrt` (the engine trap's correctly rounded
//! result) and `VectorNormalize` transcribed from
//! `engine/code/qcommon/q_math.c`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill 5a: seeded pads and apexes above them with gravity 800 and others: bit-identical to the oracle"]
fn matches_aim_at_target_bits() {}

#[test]
#[ignore = "fill 5a: integrate the returned velocity under gravity (sync Gravity trajectory): vertical speed 0 at the apex time, position at the apex within float tolerance"]
fn launch_peaks_at_apex() {}

#[test]
#[ignore = "fill 5a: zero horizontal distance: x and y exactly 0, z = time * gravity"]
fn apex_straight_above_is_vertical() {}

#[test]
#[ignore = "fill 5a: height 0 and negative: ApexNotAbove (stock: removes the pad, or NaN)"]
fn apex_not_above_is_rejected() {}

#[test]
#[ignore = "fill 5a: gravity 0, negative, NaN, inf: BadGravity"]
fn bad_gravity_is_rejected() {}

#[test]
#[ignore = "fill 5a: NaN or inf in start or apex, and an overflowing result: NonFinite, never NaN out"]
fn non_finite_inputs_are_rejected() {}
