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
    let _ = (a, b, frac);
    todo!("fill: move antilag::lerp (rust/antilag/src/history.rs) here verbatim")
}

/// [`lerp`] per component, written out per component in the same
/// expression (no closure, no `map`), so each lane is bit identical to
/// [`lerp`] on that lane.
pub fn lerp_vec3(a: Vec3, b: Vec3, frac: f32) -> Vec3 {
    let _ = (a, b, frac);
    todo!(
        "fill: move antilag::lerp_vec3 (rust/antilag/src/history.rs) here verbatim; \
         sync::math::lerp is the same expression and becomes `pub use lerp_vec3 as lerp`"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: move antilag history.rs lerp_matches_client_arithmetic_bit_for_bit"]
    fn lerp_matches_client_arithmetic_bit_for_bit() {
        // lerp(a, b, frac).to_bits() == (a + frac * (b - a)).to_bits()
        // on values where (1 - frac) * a + frac * b rounds differently
        // ((0.1, 0.3, 0.7), (1e8, 1, 0.5), ...); exact a at frac == 0;
        // lerp_vec3 lane i equals lerp on lane i by bits.
        todo!()
    }
}
