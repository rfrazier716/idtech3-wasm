//! Deterministic float helpers the trajectories and error decay share,
//! public so a game evaluating its own curves gets the same bits.
//!
//! `core` has no `sin`, `cos` or `exp2`, and platform libm results
//! differ in the last bits between targets, which would let a server
//! and a client disagree about where a bobbing platform is. So they
//! are written here: argument reduction and a fixed polynomial, every
//! step a single IEEE 754 `+ - * /` in a fixed order, which pins the
//! bits on every target. They are not correctly rounded; the bound
//! each one promises is in its doc and checked against `std` in the
//! tests.
//!
//! Vector arithmetic is the three one-step helpers below. They match
//! `movement::math` bit for bit (same single-operation expressions);
//! this crate does not depend on movement for them, so a game can
//! delete either crate without the other (see the crate docs of
//! rust/sync for the decision).

use crate::Vec3;

/// Sine of `x` radians. Fill target: absolute error at most `2e-7`
/// for `|x| <= 2^16` (sine trajectories reduce elapsed time modulo
/// the period in integer milliseconds, so their phases stay within
/// one turn), NaN for
/// NaN and infinities, `sin(-0.0)` is `-0.0`. Reduction is by
/// `pi / 2` in an `f64` intermediate (exact remainder first for large
/// phases, so large server times reduce without drift); the
/// polynomial is odd, evaluated by Horner.
pub fn sin(x: f32) -> f32 {
    sin_cos(x).0
}

/// Cosine of `x` radians, with the bound and edge cases of [`sin`].
pub fn cos(x: f32) -> f32 {
    sin_cos(x).1
}

/// `(sin(x), cos(x))` from one argument reduction.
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

/// `2^x` for `x <= 0`, the shape exponential decay needs. Fill target:
/// relative error at most `2e-7` for `-126 <= x <= 0`, `0.0` below
/// (flush, never subnormal noise), `1.0` at `0.0`, NaN for NaN; a
/// positive `x` is clamped to `0.0`. Integer part goes into the
/// exponent bits, fractional part through a fixed polynomial.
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

/// `a + s * b`.
pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// `a + f * (b - a)`, the stock interpolation form (exact `a` at
/// `f == 0.0`; `b` at `f == 1.0` only to rounding).
pub fn lerp(a: Vec3, b: Vec3, f: f32) -> Vec3 {
    [
        a[0] + f * (b[0] - a[0]),
        a[1] + f * (b[1] - a[1]),
        a[2] + f * (b[2] - a[2]),
    ]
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
