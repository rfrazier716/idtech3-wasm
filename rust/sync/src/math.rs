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
/// for `|x| <= 2^16` (trajectory phases stay far inside that), NaN for
/// NaN and infinities, `sin(-0.0)` is `-0.0`. Reduction is by
/// `pi / 2` in two parts (Cody-Waite) so large server times reduce
/// exactly enough; the polynomial is odd, evaluated by Horner.
pub fn sin(x: f32) -> f32 {
    sin_cos(x).0
}

/// Cosine of `x` radians, with the bound and edge cases of [`sin`].
pub fn cos(x: f32) -> f32 {
    sin_cos(x).1
}

/// `(sin(x), cos(x))` from one argument reduction.
pub fn sin_cos(x: f32) -> (f32, f32) {
    let _ = x;
    todo!("fill: Cody-Waite reduction by pi/2, quadrant select, sin/cos minimax polynomials")
}

/// `2^x` for `x <= 0`, the shape exponential decay needs. Fill target:
/// relative error at most `2e-7` for `-126 <= x <= 0`, `0.0` below
/// (flush, never subnormal noise), `1.0` at `0.0`, NaN for NaN; a
/// positive `x` is clamped to `0.0`. Integer part goes into the
/// exponent bits, fractional part through a fixed polynomial.
pub fn exp2_nonpositive(x: f32) -> f32 {
    let _ = x;
    todo!("fill: split integer/fraction, polynomial for 2^frac, scale by exponent bits")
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
    #[ignore = "fill: sin_cos"]
    fn sin_cos_edge_cases() {
        // sin(0) == 0 and cos(0) == 1 exactly; sin(-0.0) keeps the
        // sign bit; NaN and +-inf give NaN for both; sin(pi/2) and
        // cos(pi) within the bound of +1 and -1.
        todo!()
    }

    #[test]
    #[ignore = "fill: exp2_nonpositive"]
    fn exp2_edge_cases() {
        // 2^0 == 1 exactly, 2^-1 == 0.5 exactly, 2^-10 exact, every
        // integer down to -126 exact; below -126 is 0.0; positive
        // input clamps to 1.0; NaN stays NaN.
        todo!()
    }
}
