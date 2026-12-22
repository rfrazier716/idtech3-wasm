//! Which side of a plane an axis-aligned box lies on.
//!
//! The answer is a set: bit 1 when some of the box is in front (or on the
//! plane), bit 2 when some of it is behind. The planes of a map are mostly
//! axial and need one comparison; the others are asked of the two corners of
//! the box that lie farthest and nearest along the normal.
use crate::vector::Vec3;

/// A plane as the engine stores it: normal, distance, the axis it is
/// perpendicular to (3 or more when it is not), and one bit per negative
/// normal component.
#[derive(Clone, Copy, Debug)]
pub struct SidePlane {
    pub normal: Vec3,
    pub dist: f32,
    pub kind: u8,
    pub sign_bits: u8,
}

pub const IN_FRONT: u8 = 1;
pub const BEHIND: u8 = 2;

/// 1, 2 or 3 (both).
///
/// Quirks kept: an axial plane touching the box's low face counts as in front
/// only, one touching the high face as behind only; sign bits of 8 or more
/// make both corner sums zero, so the box is in front when the distance is not
/// above zero and behind when it is above zero; NaN comparisons are false.
pub fn side_of_box(p: &SidePlane, mins: Vec3, maxs: Vec3) -> u8 {
    if p.kind < 3 {
        let axis = p.kind as usize;
        if p.dist <= mins[axis] {
            return IN_FRONT;
        }
        if p.dist >= maxs[axis] {
            return BEHIND;
        }
        return IN_FRONT | BEHIND;
    }
    let mut sums = [0.0f32; 2];
    if p.sign_bits < 8 {
        for i in 0..3 {
            let b = usize::from((p.sign_bits >> i) & 1);
            sums[b] += p.normal[i] * maxs[i];
            sums[1 - b] += p.normal[i] * mins[i];
        }
    }
    let mut sides = 0;
    if sums[0] >= p.dist {
        sides = IN_FRONT;
    }
    if sums[1] < p.dist {
        sides |= BEHIND;
    }
    sides
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(normal: Vec3, dist: f32, kind: u8) -> SidePlane {
        let sign_bits = (0..3).fold(0, |a, i| a | (u8::from(normal[i] < 0.0) << i));
        SidePlane {
            normal,
            dist,
            kind,
            sign_bits,
        }
    }

    const BOX: [Vec3; 2] = [[0.0; 3], [2.0; 3]];

    #[test]
    fn axial_planes_use_the_faces() {
        let at = |d| side_of_box(&plane([0.0, 1.0, 0.0], d, 1), BOX[0], BOX[1]);
        assert_eq!(at(-1.0), 1);
        assert_eq!(at(0.0), 1);
        assert_eq!(at(1.0), 3);
        assert_eq!(at(2.0), 2);
        assert_eq!(at(3.0), 2);
        assert_eq!(at(f32::NAN), 3);
    }

    #[test]
    fn slanted_planes_use_the_nearest_and_farthest_corner() {
        let n = [-1.0, 1.0, 0.0];
        let at = |d| side_of_box(&plane(n, d, 3), BOX[0], BOX[1]);
        assert_eq!(at(-3.0), 1); // near corner -2
        assert_eq!(at(0.0), 3);
        assert_eq!(at(2.5), 2); // far corner 2
        assert_eq!(at(2.0), 3); // far corner on the plane still counts as in front
    }

    #[test]
    fn sign_bits_of_eight_or_more_zero_the_corners() {
        let mut p = plane([1.0, 1.0, 1.0], 1.0, 3);
        p.sign_bits = 8;
        assert_eq!(side_of_box(&p, BOX[0], BOX[1]), 2);
        p.dist = 0.0;
        assert_eq!(side_of_box(&p, BOX[0], BOX[1]), 1);
        p.dist = -1.0;
        assert_eq!(side_of_box(&p, BOX[0], BOX[1]), 1);
    }
}
