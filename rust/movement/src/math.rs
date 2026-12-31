//! Vector arithmetic the primitives share, public so a game calling
//! them can build wish directions with the same bits.
//!
//! `core` has no float square root, so [`sqrt`] is written here. It is
//! correctly rounded (the IEEE 754 result, bit for bit what `sqrtf` and
//! the wasm `f32.sqrt` instruction give), so a game that also computes
//! lengths elsewhere agrees with these primitives exactly. Everything
//! else is single `+ - * /` steps, which IEEE 754 already pins.

use crate::Vec3;

/// Correctly rounded square root. `+0.0` and `-0.0` map to themselves,
/// negative and NaN inputs to NaN, `+inf` to `+inf`; subnormals are
/// handled.
pub fn sqrt(x: f32) -> f32 {
    // Fill: integer square root on the significand (digit by digit or
    // one Newton step on u64 with an exact remainder check), exponent
    // halved, round to nearest even. Proven bit-exact against std's
    // f32::sqrt in tests/math_exact.rs.
    let _ = x;
    todo!("fill: correctly rounded f32 square root")
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// `a + s * b`.
pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn length(a: Vec3) -> f32 {
    sqrt(dot(a, a))
}

/// The unit vector along `a` and the length it had; `([0.0; 3], 0.0)`
/// for a zero vector.
pub fn normalize(a: Vec3) -> (Vec3, f32) {
    let _ = a;
    todo!("fill: unit vector and length, zero vector maps to zero")
}

/// `a` without its component along the unit vector `axis`.
pub fn reject(a: Vec3, axis: Vec3) -> Vec3 {
    ma(a, -dot(a, axis), axis)
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: sqrt edge cases"]
    fn sqrt_edge_cases() {
        // sqrt(+0) is +0 and sqrt(-0) is -0 (sign bit kept); sqrt(-1)
        // and sqrt(NaN) are NaN; sqrt(+inf) is +inf; sqrt of the smallest
        // subnormal is the correctly rounded 2^-74.5; perfect squares
        // (4, 9, 65536) are exact.
        todo!()
    }

    #[test]
    #[ignore = "fill: normalize"]
    fn normalize_returns_unit_vector_and_length() {
        // normalize([3, 4, 0]) is ([0.6, 0.8, 0], 5); normalize of the
        // zero vector is ([0; 3], 0), never NaN.
        todo!()
    }
}
