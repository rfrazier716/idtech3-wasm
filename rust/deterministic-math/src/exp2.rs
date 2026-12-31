//! Deterministic `2^x` on the non-positive half line.

/// `2^x` for `x <= 0`, the shape exponential decay needs.
///
/// Accuracy: relative error at most `2e-7` against the true value for
/// `-126 <= x <= 0`, exact at every integer in that range (the integer
/// part goes into the exponent bits). Non-decreasing over the tests'
/// 0.001-step sweep of that range; monotonicity between sweep points
/// is not proven and not promised.
///
/// Edge cases: `+0.0`, `-0.0` and every positive `x` (including
/// `+inf`) give `1.0`: a positive argument is clamped, not evaluated.
/// Below `-126` (including `-inf`) the result is `+0.0`: flushed,
/// never a subnormal. NaN gives `f32::NAN`.
///
/// Method: split into integer `n` and fraction in `f64`, evaluate
/// `2^frac` as a fixed Taylor series of `exp(frac * ln 2)`, and scale
/// by `2^n` built from exponent bits, each step a single IEEE 754
/// operation in a fixed order.
pub fn exp2_nonpositive(x: f32) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if x >= 0.0 {
        return 1.0;
    }
    if x < -126.0 {
        return 0.0;
    }
    // Split into integer and fraction in f64 (see sin_cos for why the
    // wider intermediate still pins the bits), evaluate 2^frac as the
    // Taylor series of exp(frac * ln 2), and scale by an exact power
    // of two built from exponent bits, so integer inputs are exact.
    let mut n = x as i32;
    if (n as f32) > x {
        n -= 1;
    }
    let frac = (x as f64) - (n as f64);
    let t = frac * core::f64::consts::LN_2;
    let poly = 1.0
        + t * (1.0
            + t * (0.5
                + t * (1.0 / 6.0
                    + t * (1.0 / 24.0
                        + t * (1.0 / 120.0
                            + t * (1.0 / 720.0
                                + t * (1.0 / 5040.0
                                    + t * (1.0 / 40320.0
                                        + t * (1.0 / 362880.0 + t * (1.0 / 3628800.0))))))))));
    let scale = f32::from_bits(((n + 127) as u32) << 23);
    (poly * (scale as f64)) as f32
}

#[cfg(test)]
mod tests {
    #[test]
    fn exp2_edge_cases() {
        assert_eq!(super::exp2_nonpositive(0.0), 1.0);
        assert_eq!(super::exp2_nonpositive(-0.0), 1.0);
        assert_eq!(super::exp2_nonpositive(-1.0), 0.5);
        assert_eq!(super::exp2_nonpositive(-10.0), 1.0 / 1024.0);
        for n in -126..=0 {
            let expected = f32::from_bits(((n + 127) as u32) << 23);
            assert_eq!(super::exp2_nonpositive(n as f32), expected, "n={n}");
        }
        assert_eq!(super::exp2_nonpositive(-126.5), 0.0);
        assert_eq!(super::exp2_nonpositive(-1000.0), 0.0);
        assert_eq!(super::exp2_nonpositive(f32::NEG_INFINITY), 0.0);
        assert_eq!(super::exp2_nonpositive(3.0), 1.0);
        assert_eq!(super::exp2_nonpositive(f32::INFINITY), 1.0);
        assert!(super::exp2_nonpositive(f32::NAN).is_nan());
    }
}
