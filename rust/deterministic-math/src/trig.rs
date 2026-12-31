//! Deterministic sine and cosine.

/// Sine of `x` radians.
///
/// Accuracy: absolute error at most `2e-7` against the true sine for
/// `abs(x) <= 2^16`. Beyond `2^16` the result is still deterministic
/// (the reduction there is an exact `f64` remainder by the `f64` value
/// of `2 * pi`), but the error grows with `abs(x)` because that value
/// is not exactly `2 * pi`, and no bound is promised: callers with
/// large phases (trajectories after hours of server time) reduce in
/// integer arithmetic first, as `sync`'s sine trajectories reduce
/// elapsed milliseconds modulo the period.
///
/// Edge cases: `sin(+0.0)` is `+0.0` and `sin(-0.0)` is `-0.0` (sign
/// bit kept); NaN and both infinities give `f32::NAN`. Subnormal
/// inputs return a value within the bound (the polynomial's leading
/// term is `x` itself).
///
/// Method: reduction by `pi / 2` to the nearest quadrant and a fixed
/// Taylor polynomial on `abs(r) <= pi / 4`, all in `f64`, every step a
/// single IEEE 754 operation in a fixed order, then one cast to `f32`.
pub fn sin(x: f32) -> f32 {
    sin_cos(x).0
}

/// Cosine of `x` radians, with the bound and the large-phase caveat of
/// [`sin`]. `cos(±0.0)` is `1.0`; NaN and both infinities give
/// `f32::NAN`.
pub fn cos(x: f32) -> f32 {
    sin_cos(x).1
}

/// `(sin(x), cos(x))` from one argument reduction. Each half is bit
/// identical to [`sin`] and [`cos`] alone.
pub fn sin_cos(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    if x == 0.0 {
        return (x, 1.0);
    }
    // Reduce and evaluate in f64: every step is a single IEEE 754
    // operation in a fixed order, so the bits are pinned on every
    // target, and the wider intermediate makes the promised f32 bound
    // hold with margin. The remainder is exact, so phases from large
    // server times reduce without drift.
    const HALF_PI: f64 = core::f64::consts::FRAC_PI_2;
    const TWO_PI: f64 = core::f64::consts::TAU;
    let mut xf = x as f64;
    if xf > 65536.0 || xf < -65536.0 {
        xf %= TWO_PI;
    }
    // Nearest quadrant: k = round(x / (pi/2)), ties away from zero via
    // the sign-aware half added before truncating cast.
    let y = xf / HALF_PI;
    let k = (y + if y >= 0.0 { 0.5 } else { -0.5 }) as i64;
    let r = xf - (k as f64) * HALF_PI;
    let r2 = r * r;
    // Taylor polynomials on |r| <= pi/4; the first dropped terms are
    // below 2e-9, far inside the bound after the f32 cast.
    let sin_r = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0
                    + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362880.0 + r2 * (-1.0 / 39916800.0))))));
    let cos_r = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40320.0 + r2 * (-1.0 / 3628800.0 + r2 * (1.0 / 479001600.0))))));
    let (sin, cos) = match k.rem_euclid(4) {
        0 => (sin_r, cos_r),
        1 => (cos_r, -sin_r),
        2 => (-sin_r, -cos_r),
        _ => (-cos_r, sin_r),
    };
    (sin as f32, cos as f32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sin_cos_edge_cases() {
        assert_eq!(super::sin(0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(super::cos(0.0), 1.0);
        assert_eq!(super::sin(-0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(super::cos(-0.0), 1.0);
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(super::sin(x).is_nan());
            assert!(super::cos(x).is_nan());
        }
        assert!((super::sin(core::f32::consts::FRAC_PI_2) - 1.0).abs() <= 2e-7);
        assert!((super::cos(core::f32::consts::PI) + 1.0).abs() <= 2e-7);
        assert!(super::sin(core::f32::consts::PI).abs() <= 2e-7);
        assert!((super::cos(core::f32::consts::TAU) - 1.0).abs() <= 2e-7);
    }
}
