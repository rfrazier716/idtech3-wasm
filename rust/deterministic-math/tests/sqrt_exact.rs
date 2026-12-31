//! `deterministic_math::sqrt` is correctly rounded: bit-identical to std's
//! `f32::sqrt` (IEEE 754), which integration tests can name because
//! they link std.

fn check(bits: u32) {
    let x = f32::from_bits(bits);
    let got = deterministic_math::sqrt(x);
    let want = x.sqrt();
    if want.is_nan() {
        assert!(
            got.is_nan(),
            "sqrt({x}) bits {bits:#010x}: got {got}, want NaN"
        );
    } else {
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "sqrt({x}) bits {bits:#010x}: got {got}, want {want}"
        );
    }
}

#[test]
fn sqrt_matches_std_bit_for_bit() {
    // Every f32 bit pattern in a strided sweep of all 2^32 (stride 251,
    // plus every subnormal boundary, powers of two, and 0x7f7f_ffff):
    // deterministic_math::sqrt(x).to_bits() == x.sqrt().to_bits(), NaN
    // inputs compared as is_nan on both sides.
    let mut bits: u64 = 0;
    while bits < (1u64 << 32) {
        check(bits as u32);
        bits += 251;
    }
    // Subnormal boundaries and neighbours, both signs.
    for base in [0u32, 1, 2, 0x007f_ffff, 0x0080_0000, 0x0080_0001] {
        for delta in [0u32, 1, 2] {
            check(base.wrapping_add(delta));
            check(base.wrapping_add(delta) | 0x8000_0000);
        }
    }
    // Powers of two and neighbours, both signs, plus largest finite.
    for exp in 0u32..255 {
        let base = exp << 23;
        for delta in [0u32, 1, 0x7f_ffff] {
            check(base | delta);
            check(base | delta | 0x8000_0000);
        }
    }
    check(0x7f7f_ffff);
    check(0xff7f_ffff);
    check(0x7f80_0000); // +inf
    check(0xff80_0000); // -inf
    check(0x7fc0_0000); // NaN
}

#[test]
fn sqrt_every_subnormal_matches_std() {
    // All positive subnormals exhaustively: the normalization loop
    // is the only path that differs from normal inputs.
    for bits in 1u32..=0x007f_ffff {
        check(bits);
    }
    for bits in [1u32, 2, 0x0040_0000, 0x007f_ffff] {
        assert!(deterministic_math::sqrt(f32::from_bits(bits | 0x8000_0000)).is_nan());
    }
}

#[test]
fn sqrt_signed_zero_and_nan_are_canonical() {
    assert_eq!(deterministic_math::sqrt(0.0).to_bits(), 0x0000_0000);
    assert_eq!(deterministic_math::sqrt(-0.0).to_bits(), 0x8000_0000);
    for bits in [
        0xbf80_0000u32,
        0xff80_0000,
        0x7fc0_0000,
        0xffc0_0001,
        0x7f80_0001,
        0xffa0_0000,
    ] {
        assert_eq!(
            deterministic_math::sqrt(f32::from_bits(bits)).to_bits(),
            f32::NAN.to_bits(),
            "bits {bits:#010x}"
        );
    }
}
