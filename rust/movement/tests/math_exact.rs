//! `movement::math::sqrt` is correctly rounded: bit-identical to std's
//! `f32::sqrt` (IEEE 754), which integration tests can name because
//! they link std.

#[test]
#[ignore = "fill: math::sqrt"]
fn sqrt_matches_std_bit_for_bit() {
    // Every f32 bit pattern in a strided sweep of all 2^32 (stride 251,
    // plus every subnormal boundary, powers of two, and 0x7f7f_ffff):
    // movement::math::sqrt(x).to_bits() == x.sqrt().to_bits(), NaN
    // inputs compared as is_nan on both sides.
    let _ = movement::math::sqrt;
    todo!()
}
