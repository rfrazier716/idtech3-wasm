//! Identities the vector and lerp docs promise, over sweeps and edge
//! values.

#[test]
#[ignore = "fill: new leaf case"]
fn lerp_endpoints_and_expression() {
    // lerp(a, b, 0.0) == a for finite a, b, by bits for non-zero a;
    // a == -0.0 comes back +0.0 when b - a > 0 and -0.0 when b - a < 0
    // (IEEE zero-sum sign), as the doc states; lerp(a, b, f) bits equal
    // a + f * (b - a) over a sweep; lerp_vec3 lane i equals lerp on
    // lane i by bits; lerp(a, a, f) == a for finite a.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn ops_match_their_documented_expression() {
    // add, sub, scale, ma, dot, cross and reject equal the expression
    // written in each doc, by bits, over a fixed input table (ma is
    // multiply then add, never fused: compare against an explicit
    // two-step computation, and check one input where mul_add would
    // round differently).
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn cross_and_reject_identities() {
    // cross(a, a) == [0; 3]; cross(x, y) == z for the unit axes;
    // dot(cross(a, b), a) within a scaled epsilon of 0; reject(a,
    // axis) is orthogonal to a unit axis within epsilon and
    // reject(axis, axis) ~ 0.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn length_and_normalize_edges() {
    // length is sqrt(dot(a, a)) by bits; normalize of [0; 3], [-0.0;
    // 3] and a subnormal vector whose squared length underflows gives
    // ([0.0; 3], 0.0) with positive zeroes; normalize of a finite
    // non-zero vector gives a length equal to length(a) by bits and a
    // unit vector whose length is within a small ulp bound of 1 (the
    // fill measures the worst case over the sweep and writes the
    // bound into normalize's doc); infinite components give length
    // +inf and a NaN lane; a NaN component gives NaN length and lanes
    // (is_nan only).
    todo!()
}

#[test]
#[ignore = "fill: new leaf case, digests recorded from pre-migration movement::math, antilag and sync"]
fn vector_and_lerp_bits_digest_matches_reviewed_tier_a() {
    // FNV-1a 64 over to_bits of add, sub, scale, ma, dot, cross,
    // length, normalize, reject, lerp and lerp_vec3 on a fixed
    // pseudo-random input table (a fixed integer LCG, no rand crate):
    // equals the constants recorded from movement::math,
    // antilag::{lerp, lerp_vec3} and sync::math::{ma, scale, lerp} at
    // 779130b, before any code moved. sync::math::ma and ::scale must
    // give the same digest as movement::math's, which proves the
    // duplicates were expression-identical before one copy is kept.
    todo!()
}
