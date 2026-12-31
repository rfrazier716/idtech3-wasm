//! Correctly rounded square root.

/// Correctly rounded square root: the IEEE 754 result, bit for bit
/// what `sqrtf` and the wasm `f32.sqrt` instruction give, so code that
/// also computes lengths elsewhere agrees exactly.
///
/// `+0.0` and `-0.0` map to themselves (sign bit kept), `+inf` to
/// `+inf`; negative inputs, `-inf` and NaN map to the canonical
/// `f32::NAN`. Subnormal inputs are normalized first and give the
/// correctly rounded (normal) result. Integer-only: no float operation
/// after the bits are read, so nothing depends on the target's FPU.
pub fn sqrt(x: f32) -> f32 {
    let bits = x.to_bits();
    let sign = bits & 0x8000_0000;
    let exp_field = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;
    if exp_field == 0xff {
        // Infinity keeps its sign only when positive; a negative
        // infinity and every NaN map to NaN, as sqrtf does.
        return if frac == 0 && sign == 0 { x } else { f32::NAN };
    }
    if exp_field == 0 && frac == 0 {
        return x; // Both zeroes map to themselves, sign bit kept.
    }
    if sign != 0 {
        return f32::NAN;
    }
    // Write x = (m / 2^23) * 2^e with m a 24-bit significand, then
    // make e even (doubling m when it is odd) so the square root is
    // sqrt(m / 2^23) * 2^(e/2) with the first factor in [1, 2).
    let (mut m, mut e) = if exp_field == 0 {
        // Subnormal: value is (frac / 2^23) * 2^-126; normalize m.
        let mut m = frac as u64;
        let mut e = -126i32;
        while m < (1 << 23) {
            m <<= 1;
            e -= 1;
        }
        (m, e)
    } else {
        ((frac | (1 << 23)) as u64, exp_field - 127)
    };
    if e % 2 != 0 {
        m <<= 1;
        e -= 1;
    }
    // The result significand, scaled by 2^23, is sqrt(m * 2^23).
    // Take its integer floor s and remainder r; the true value is
    // s + delta with (s + 1/2)^2 = s^2 + s + 1/4, so it rounds up
    // exactly when r > s. No tie is possible, which makes this
    // round-to-nearest with no even case to break.
    let n = m << 23;
    let mut s = isqrt(n);
    let r = n - s * s;
    if r > s {
        s += 1;
    }
    let mut result_exp = e / 2 + 127;
    if s >= (1 << 24) {
        s >>= 1;
        result_exp += 1;
    }
    debug_assert!(((1 << 23)..(1 << 24)).contains(&s));
    debug_assert!((0..0xff).contains(&result_exp));
    f32::from_bits(((result_exp as u32) << 23) | ((s as u32) & 0x007f_ffff))
}

fn isqrt(n: u64) -> u64 {
    let mut root = 0u64;
    let mut bit = 1u64 << 46;
    let mut rest = n;
    while bit != 0 {
        if rest >= root + bit {
            rest -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root
}

#[cfg(test)]
mod tests {
    use super::sqrt;

    #[test]
    fn sqrt_edge_cases() {
        assert_eq!(sqrt(0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(sqrt(-0.0).to_bits(), (-0.0f32).to_bits());
        assert!(sqrt(-1.0).is_nan());
        assert!(sqrt(f32::NAN).is_nan());
        assert!(sqrt(f32::NEG_INFINITY).is_nan());
        assert_eq!(sqrt(f32::INFINITY), f32::INFINITY);
        // Smallest subnormal is 2^-149; its root is 2^-74.5, a normal
        // number with significand sqrt(2). Bit-exactness against std
        // over a sweep is tests/sqrt_exact.rs; here the value must be
        // the correctly rounded one, whose square brackets 2^-149.
        let tiny = f32::from_bits(1);
        let root = sqrt(tiny);
        assert!(root > 0.0 && root.is_normal());
        assert_eq!(root.to_bits(), 0x1a35_04f3);
        for (x, want) in [(4.0, 2.0), (9.0, 3.0), (65536.0, 256.0), (0.25, 0.5)] {
            assert_eq!(sqrt(x), want, "sqrt({x})");
        }
        assert!((sqrt(2.0) - core::f32::consts::SQRT_2).abs() < 1e-7);
    }
}
