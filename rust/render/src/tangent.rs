//! The surface frame of a model's triangles: which way the picture's two axes
//! run across a triangle, and from them the tangent a vertex is lit with.
//!
//! Method of Lengyel, "Computing Tangent Space Basis Vectors for an Arbitrary
//! Mesh" (2001).

use crate::vector::{Vec3, cross, dot, minus, plus, square_root, times};

/// A point on the picture.
pub type Uv = [f32; 2];

/// How the picture's two axes run across the triangle `a b c`: `(s, t)`, the
/// change of position for one unit along each axis, not normalized. A triangle
/// that covers no area of the picture has no direction: both come out as zero
/// (and not-a-number when the corners already are).
pub fn picture_axes(corners: [Vec3; 3], picture: [Uv; 3]) -> (Vec3, Vec3) {
    let (a, b, c) = (corners[0], corners[1], corners[2]);
    let e1 = minus(b, a);
    let e2 = minus(c, a);
    let s1 = picture[1][0] - picture[0][0];
    let s2 = picture[2][0] - picture[0][0];
    let t1 = picture[1][1] - picture[0][1];
    let t2 = picture[2][1] - picture[0][1];

    let area = s1 * t2 - s2 * t1;
    let scale = if area != 0.0 { 1.0 / area } else { area };
    let along = |first: f32, second: f32, e1: f32, e2: f32| (first * e1 - second * e2) * scale;
    let s = [0, 1, 2].map(|i| along(t2, t1, e1[i], e2[i]));
    let t = [0, 1, 2].map(|i| along(s1, s2, e2[i], e1[i]));
    (s, t)
}

/// Length one, but a vector whose squared length is zero stays as it is, even if
/// it is not zero (a tiny one squares to nothing): the frame keeps such a tangent.
fn normalized(a: Vec3) -> Vec3 {
    let squared = dot(a, a);
    if squared == 0.0 {
        a
    } else {
        times(a, 1.0 / square_root(squared))
    }
}

/// A vertex's frame.
#[derive(Clone, Copy, Debug)]
pub struct VertexFrame {
    /// Along the picture's s axis, square to the normal, length one.
    pub tangent: Vec3,
    /// Square to both normal and tangent; length one if they were.
    pub bitangent: Vec3,
    /// -1 when the picture is mirrored on this surface, else 1.
    pub handedness: f32,
}

impl VertexFrame {
    /// The frame at a vertex with `normal`, on a triangle whose picture axes are `s` and `t`.
    pub fn at(normal: Vec3, s: Vec3, t: Vec3) -> VertexFrame {
        let tangent = normalized(plus(s, times(normal, -dot(normal, s))));
        let handedness = if dot(cross(normal, s), t) < 0.0 {
            -1.0
        } else {
            1.0
        };
        VertexFrame {
            tangent,
            bitangent: cross(normal, tangent),
            handedness,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_follow_the_picture() {
        // The picture is stretched 2x along s: a unit of s covers 0.5 of the position.
        let (s, t) = picture_axes(
            [[0.0; 3], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        );
        assert_eq!((s, t), ([2.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    }

    #[test]
    fn no_area_no_direction() {
        let (s, t) = picture_axes(
            [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.5, 0.5]; 3],
        );
        assert_eq!((s, t), ([0.0; 3], [0.0; 3]));
    }

    #[test]
    fn frame_is_square_and_mirror_flips_handedness() {
        let f = VertexFrame::at([0.0, 0.0, 1.0], [3.0, 0.0, 0.5], [0.0, 2.0, 0.0]);
        assert_eq!(f.tangent, [1.0, 0.0, 0.0]);
        assert_eq!(f.bitangent, [0.0, 1.0, 0.0]);
        assert_eq!(f.handedness, 1.0);
        assert_eq!(
            VertexFrame::at([0.0, 0.0, 1.0], [3.0, 0.0, 0.0], [0.0, -2.0, 0.0]).handedness,
            -1.0
        );
    }
}
