//! Layer 1 swing damping: each kept stock behavior from the
//! `anim::swing` docs, plus a test-local reference model swept against
//! the crate.
//!
//! Scaffold: every case is a fill point.

#[test]
#[ignore = "fill: inside the swing tolerance a resting angle does not start swinging"]
fn within_tolerance_stays_put() {}

#[test]
#[ignore = "fill: beyond the swing tolerance the angle starts swinging the same step"]
fn beyond_tolerance_starts_swinging() {}

#[test]
#[ignore = "fill: speed multiplier 0.5 under half tolerance, 1 under tolerance, 2 beyond"]
fn speed_ramps_with_distance() {}

#[test]
#[ignore = "fill: reaching or passing the destination lands on it exactly and stops swinging, both directions"]
fn arrives_exactly_and_stops() {}

#[test]
#[ignore = "fill: a destination beyond the clamp tolerance pulls the angle to dest -/+ (clamp - 1)"]
fn clamp_tolerance_pulls_to_edge() {}

#[test]
#[ignore = "fill: swings the short way across the 180/-180 seam"]
fn wraps_across_the_seam() {}

#[test]
#[ignore = "fill: every result is on the 16-bit short circle (angle_mod idempotent on it)"]
fn results_are_quantized() {}

#[test]
#[ignore = "fill: dt_ms <= 0 moves nothing but still clamps"]
fn non_positive_dt_only_clamps() {}

#[test]
#[ignore = "fill: test-local reference model of the stock swing agrees bitwise over a sweep of tolerances, speeds and dt"]
fn agrees_with_reference_model_over_sweep() {}
