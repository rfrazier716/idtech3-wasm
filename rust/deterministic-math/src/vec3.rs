//! Three-vector arithmetic. Every function but [`length`] and
//! [`normalize`] is single IEEE 754 operations in the order written in
//! its doc, which pins the bits; those two add one [`crate::sqrt`].

use crate::Vec3;

/// `a + b` per component.
pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    let _ = (a, b);
    todo!("fill: move movement::math::add (rust/movement/src/math.rs) verbatim")
}

/// `a - b` per component.
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    let _ = (a, b);
    todo!("fill: move movement::math::sub verbatim")
}

/// `a * s` per component.
pub fn scale(a: Vec3, s: f32) -> Vec3 {
    let _ = (a, s);
    todo!("fill: move movement::math::scale verbatim (sync::math::scale is identical)")
}

/// `a + s * b` per component (multiply, then add; never fused).
pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    let _ = (a, s, b);
    todo!("fill: move movement::math::ma verbatim (sync::math::ma is identical)")
}

/// `a[0] * b[0] + a[1] * b[1] + a[2] * b[2]`, summed left to right.
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    let _ = (a, b);
    todo!("fill: move movement::math::dot verbatim")
}

/// The right-handed cross product `a x b`, each lane
/// `a[i] * b[j] - a[j] * b[i]` in the stock order.
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    let _ = (a, b);
    todo!("fill: move movement::math::cross verbatim")
}

/// `sqrt(dot(a, a))`, correctly rounded from the dot product (the dot
/// product itself rounds per step). Infinite components give `+inf`;
/// a NaN component gives NaN.
pub fn length(a: Vec3) -> f32 {
    let _ = a;
    todo!("fill: move movement::math::length verbatim")
}

/// The unit vector along `a` and the length it had, as
/// `scale(a, 1.0 / length(a))` (a reciprocal then three multiplies,
/// not three divides). A zero vector, either sign of zero in each
/// lane, gives `([0.0; 3], 0.0)` with positive zeroes. A subnormal
/// vector whose squared length underflows to zero counts as zero.
/// Non-finite input is not special-cased: an infinite lane comes out
/// NaN (`inf * 0`) beside a length of `+inf`, a NaN lane makes every
/// lane and the length NaN.
pub fn normalize(a: Vec3) -> (Vec3, f32) {
    let _ = a;
    todo!("fill: move movement::math::normalize verbatim")
}

/// `a` without its component along the unit vector `axis`:
/// `ma(a, -dot(a, axis), axis)`. `axis` is not normalized here; a
/// non-unit axis gives the caller's arithmetic, not a projection.
pub fn reject(a: Vec3, axis: Vec3) -> Vec3 {
    let _ = (a, axis);
    todo!("fill: move movement::math::reject verbatim")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: move movement math.rs normalize_returns_unit_vector_and_length"]
    fn normalize_returns_unit_vector_and_length() {
        // normalize([3, 4, 0]) == (~[0.6, 0.8, 0], 5); zero vector
        // gives ([0; 3], 0).
        todo!()
    }
}
