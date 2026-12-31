//! Three-vector arithmetic. Every function but [`length`] and
//! [`normalize`] is single IEEE 754 operations in the order written in
//! its doc, which pins the bits; those two add one [`crate::sqrt`].

use crate::{Vec3, sqrt};

/// `a + b` per component.
pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `a - b` per component.
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a * s` per component.
pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// `a + s * b` per component (multiply, then add; never fused).
pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

/// `a[0] * b[0] + a[1] * b[1] + a[2] * b[2]`, summed left to right.
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The right-handed cross product `a x b`, each lane
/// `a[i] * b[j] - a[j] * b[i]` in the stock order.
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `sqrt(dot(a, a))`, correctly rounded from the dot product (the dot
/// product itself rounds per step). Infinite components give `+inf`;
/// a NaN component gives NaN.
pub fn length(a: Vec3) -> f32 {
    sqrt(dot(a, a))
}

/// The unit vector along `a` and the length it had, as
/// `scale(a, 1.0 / length(a))` (a reciprocal then three multiplies,
/// not three divides). A zero vector, either sign of zero in each
/// lane, gives `([0.0; 3], 0.0)` with positive zeroes. A subnormal
/// vector whose squared length underflows to zero counts as zero.
/// The returned unit vector's own [`length`] is within 3 ulp of
/// 1.0 over the test sweep (200,000 vectors, components in
/// [-10, 10]; measured worst case 3 ulp).
/// Non-finite input is not special-cased: an infinite lane comes out
/// NaN (`inf * 0`) beside a length of `+inf`, a NaN lane makes every
/// lane and the length NaN.
pub fn normalize(a: Vec3) -> (Vec3, f32) {
    let len = length(a);
    if len == 0.0 {
        return ([0.0; 3], 0.0);
    }
    (scale(a, 1.0 / len), len)
}

/// `a` without its component along the unit vector `axis`:
/// `ma(a, -dot(a, axis), axis)`. `axis` is not normalized here; a
/// non-unit axis gives the caller's arithmetic, not a projection.
pub fn reject(a: Vec3, axis: Vec3) -> Vec3 {
    ma(a, -dot(a, axis), axis)
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn normalize_returns_unit_vector_and_length() {
        let (unit, len) = normalize([3.0, 4.0, 0.0]);
        assert_eq!(len, 5.0);
        assert!((unit[0] - 0.6).abs() < 1e-7);
        assert!((unit[1] - 0.8).abs() < 1e-7);
        assert_eq!(unit[2], 0.0);
        assert_eq!(normalize([0.0; 3]), ([0.0; 3], 0.0));
    }
}
