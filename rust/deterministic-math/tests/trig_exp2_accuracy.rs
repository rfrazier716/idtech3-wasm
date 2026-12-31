//! `sin`, `cos`, `sin_cos` and `exp2_nonpositive` against std
//! (available to tests, not to the crate): the error bounds the docs
//! promise, over sweeps, plus a bits digest that pins the reviewed
//! Tier A output. The bound sweeps move here from
//! rust/sync/tests/math_accuracy.rs; the leaf owns them after
//! migration.

#[test]
#[ignore = "fill: move sync tests/math_accuracy.rs sin_cos_within_bound_of_std verbatim"]
fn sin_cos_within_bound_of_std() {
    // Dense near zero (step 0.001 on [-20, 20]), dense near multiples
    // of pi/2 across abs(x) <= 2^16 (offsets 0, ±0.001, ±0.01), coarse
    // over the full range: worst absolute error <= 2e-7 for sin and
    // cos; sin_cos halves bit identical to sin and cos.
    todo!()
}

#[test]
#[ignore = "fill: move sync tests/math_accuracy.rs exp2_within_bound_of_std verbatim"]
fn exp2_within_bound_of_std() {
    // Step 0.001 on (-126, 0]: relative error <= 2e-7, non-decreasing
    // along the sweep, exactly 1 at 0. New beside the moved sweep:
    // x == -126.0 exactly gives 2^-126 by bits (the doc's closed
    // lower end) and the next f32 below -126 gives +0.0.
    todo!()
}

#[test]
#[ignore = "fill: move sync tests/math_accuracy.rs math_is_bit_identical_across_repeated_calls"]
fn math_is_bit_identical_across_repeated_calls() {
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn subnormal_and_signed_zero_arguments() {
    // sin(±0) keeps the sign bit; cos(±0) == 1.0; for subnormal x of
    // both signs, sin(x) is within 2e-7 of x with x's sign and cos(x)
    // is 1.0; exp2_nonpositive of a negative subnormal is 1.0 (within
    // bound of 2^x, which rounds to 1); exp2_nonpositive(-0.0) is 1.0.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn non_finite_arguments() {
    // sin, cos, sin_cos of NaN (several payloads, both signs), +inf
    // and -inf give NaN; exp2_nonpositive(NaN) is NaN, of +inf is 1.0,
    // of -inf is +0.0 by bits.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn large_phases_are_deterministic_and_reduce_exactly() {
    // abs(x) in (2^16, f32::MAX]: results are finite, in [-1, 1], and
    // repeat bit for bit; sin_cos(x) bits equal sin_cos of the f64
    // remainder path the doc describes (x and x + k * f64 TAU for
    // the reduction boundary just above 2^16). No accuracy bound is
    // asserted beyond 2^16, matching the doc; a test that asserted
    // one would be promising behavior the function does not have.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case, digest recorded from the pre-migration sync::math"]
fn bits_digest_matches_reviewed_tier_a() {
    // FNV-1a 64 over to_bits of sin_cos(x) for a fixed input set
    // (i * 0.37 for i in -10_000..=10_000, the quadrant offsets
    // above, and 4096 large phases), and of exp2_nonpositive over
    // step 0.001 on [-126, 0]: equals the constant recorded by
    // running the same digest on sync::math at 779130b before any
    // code moved. Pins that the move changed no bits, and stays as a
    // regression pin afterwards.
    todo!()
}
