//! Linear interpolation in the stock client form.

use crate::Vec3;

/// `a + f * (b - a)`, in exactly that order: the stock client
/// interpolation arithmetic, so a server rewinding history and a
/// client interpolating snapshots agree bit for bit.
///
/// Exactly `a` at `frac == 0.0` when `b - a` is finite (finite `a` and
/// `b` whose difference does not overflow; an overflowed difference
/// gives `0 * inf`, NaN). An `a` of `-0.0` comes back `+0.0` when
/// `b - a` is positive, since `-0.0 + 0.0` is `+0.0`. `b` at
/// `frac == 1.0` only to rounding. Not the same bits as
/// `(1 - frac) * a + frac * b`, which is a different expression and is
/// not offered. `frac` outside `[0, 1]` extrapolates along the same
/// formula.
pub fn lerp(a: f32, b: f32, frac: f32) -> f32 {
    a + frac * (b - a)
}

/// [`lerp`] per component, written out per component in the same
/// expression (no closure, no `map`), so each lane is bit identical to
/// [`lerp`] on that lane.
pub fn lerp_vec3(a: Vec3, b: Vec3, frac: f32) -> Vec3 {
    [
        a[0] + frac * (b[0] - a[0]),
        a[1] + frac * (b[1] - a[1]),
        a[2] + frac * (b[2] - a[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::{lerp, lerp_vec3};

    #[test]
    fn lerp_matches_client_arithmetic_bit_for_bit() {
        // a + frac * (b - a) in that order, compared with to_bits on
        // values where (1 - frac) * a + frac * b rounds differently.
        let cases = [
            (0.1f32, 0.3f32, 0.7f32),
            (1.0e8, 1.0, 0.5),
            (-1234.5, 987.25, 0.1),
            (0.0, 1.0, 0.25),
            (5.0, 5.0, 0.9),
        ];
        for (a, b, frac) in cases {
            assert_eq!(lerp(a, b, frac).to_bits(), (a + frac * (b - a)).to_bits());
        }
        assert_eq!(lerp(2.0, 6.0, 0.0).to_bits(), 2.0f32.to_bits());
        let v = lerp_vec3([0.1, 1.0e8, -3.0], [0.3, 1.0, 7.0], 0.7);
        assert_eq!(v[0].to_bits(), lerp(0.1, 0.3, 0.7).to_bits());
        assert_eq!(v[1].to_bits(), lerp(1.0e8, 1.0, 0.5 + 0.2).to_bits());
        assert_eq!(v[2], 4.0);
    }
}
