//! `deterministic_math::sqrt` is correctly rounded: bit-identical to
//! std's `f32::sqrt` (IEEE 754), which integration tests can name
//! because they link std. This sweep moves here from
//! rust/movement/tests/math_exact.rs; the leaf owns it after migration.

#[test]
#[ignore = "fill: move movement tests/math_exact.rs sweep verbatim, renamed to deterministic_math"]
fn sqrt_matches_std_bit_for_bit() {
    // Every f32 bit pattern in a strided sweep of all 2^32 (stride
    // 251), plus subnormal boundaries and neighbours (0, 1, 2,
    // 0x007f_ffff, 0x0080_0000, 0x0080_0001, +0..2, both signs),
    // every power of two and its neighbours (both signs), the largest
    // finite of both signs, ±inf and NaN: got.to_bits() ==
    // want.to_bits(), NaN compared as is_nan on both sides.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn sqrt_every_subnormal_matches_std() {
    // All 2^23 - 1 positive subnormals (0x0000_0001..=0x007f_ffff),
    // exhaustively: the normalization loop is the only path that
    // differs from normal inputs, so it gets full coverage, not a
    // stride. Negative subnormals give NaN.
    todo!()
}

#[test]
#[ignore = "fill: new leaf case"]
fn sqrt_signed_zero_and_nan_are_canonical() {
    // sqrt(+0.0) bits 0x0000_0000, sqrt(-0.0) bits 0x8000_0000;
    // negative normals, -inf, and quiet and signalling NaNs of any
    // payload and sign give exactly f32::NAN's bits (the function
    // returns the constant, not the input).
    todo!()
}
