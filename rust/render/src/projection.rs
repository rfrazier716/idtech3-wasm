//! The matrix that squeezes a camera's view pyramid into the unit cube.
//!
//! Two steps, as the renderer takes them: the sides (from how far the lens
//! reaches at the projection distance, and how far the eye is shifted for
//! stereo), then the depth (near and far limits; a portal view tilts the near
//! plane to the portal's surface so nothing behind it is drawn).
//!
//! The matrix is column-major, 16 floats, as the graphics API takes it. The
//! sides step writes only the sides' entries and the depth step only the depth
//! ones, so a caller that runs only one keeps whatever the rest held.

use crate::vector::{Vec3, dot, plus, times};

/// How far a lens reaches at the projection distance `z_proj`.
#[derive(Clone, Copy, Debug)]
pub struct Reach {
    pub x_max: f32,
    pub y_max: f32,
    pub z_proj: f32,
    /// Sideways shift of the eye, scaled by the stereo rules; zero for mono.
    pub stereo: f32,
}

/// The sides of the matrix: entries 0, 4, 8, 12 (x), 1, 5, 9, 13 (y) and 3, 7, 11, 15 (w).
pub fn set_sides(m: &mut [f32; 16], lens: Reach) {
    let Reach {
        x_max,
        y_max,
        z_proj,
        stereo,
    } = lens;
    let (x_min, y_min) = (-x_max, -y_max);
    let width = x_max - x_min;
    let height = y_max - y_min;
    m[0] = 2.0 * z_proj / width;
    m[4] = 0.0;
    m[8] = (x_max + x_min + 2.0 * stereo) / width;
    m[12] = 2.0 * z_proj * stereo / width;
    m[1] = 0.0;
    m[5] = 2.0 * z_proj / height;
    m[9] = (y_max + y_min) / height;
    m[13] = 0.0;
    m[3] = 0.0;
    m[7] = 0.0;
    m[11] = -1.0;
    m[15] = 0.0;
}

/// A plane a portal view must not draw behind, in world space.
#[derive(Clone, Copy, Debug)]
pub struct PortalPlane {
    pub normal: Vec3,
    pub dist: f32,
    /// The camera's forward, left and up, and where it stands.
    pub axis: [Vec3; 3],
    pub origin: Vec3,
}

/// -1, 0 or 1; anything that is not at least zero (not a number too) is -1.
fn sign(x: f32) -> f32 {
    if x >= 0.0 {
        f32::from(u8::from(x != 0.0))
    } else {
        -1.0
    }
}

/// The depth entries 2, 6, 10 and 14. They read the sides' entries 0, 5, 8 and 9
/// for a portal, so run `set_sides` first.
pub fn set_depth(m: &mut [f32; 16], z_near: f32, z_far: f32, portal: Option<PortalPlane>) {
    let depth = z_far - z_near;
    m[2] = 0.0;
    m[6] = 0.0;
    m[10] = -(z_far + z_near) / depth;
    m[14] = -2.0 * z_far * z_near / depth;

    let Some(p) = portal else { return };
    // The portal plane in camera space.
    let n = p.normal;
    let plane = [
        -dot(p.axis[1], n),
        dot(p.axis[2], n),
        -dot(p.axis[0], n),
        dot(n, p.origin) - p.dist,
    ];
    // Lengyel, "Modifying the Projection Matrix to Perform Oblique Near-plane
    // Clipping", Terathon Software, 2004.
    let q = [
        (sign(plane[0]) + m[8]) / m[0],
        (sign(plane[1]) + m[9]) / m[5],
        -1.0,
        (1.0 + m[10]) / m[14],
    ];
    let along = plane[0] * q[0] + plane[1] * q[1] + plane[2] * q[2] + plane[3] * q[3];
    let scale = 2.0 / along;
    m[2] = plane[0] * scale;
    m[6] = plane[1] * scale;
    m[10] = plane[2] * scale + 1.0;
    m[14] = plane[3] * scale;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_lens() {
        let mut m = [7.0; 16];
        set_sides(
            &mut m,
            Reach {
                x_max: 2.0,
                y_max: 1.0,
                z_proj: 1.0,
                stereo: 0.0,
            },
        );
        assert_eq!((m[0], m[5], m[8], m[9], m[11]), (0.5, 1.0, 0.0, 0.0, -1.0));
        assert_eq!(m[2], 7.0, "depth entries untouched");
    }

    #[test]
    fn depth_without_portal() {
        let mut m = [0.0; 16];
        set_depth(&mut m, 4.0, 12.0, None);
        assert_eq!((m[10], m[14]), (-2.0, -12.0));
    }

    #[test]
    fn signs() {
        assert_eq!(
            [sign(3.0), sign(0.0), sign(-0.0), sign(-2.0), sign(f32::NAN)],
            [1.0, 0.0, 0.0, -1.0, -1.0]
        );
    }
}

/// A view through a box (the sun's shadow cameras): the matrix that maps the
/// box to the unit cube, and the planes of the box's five sides.
#[derive(Clone, Copy, Debug)]
pub struct Boxed {
    /// Column-major, 16 floats; every entry is written.
    pub matrix: [f32; 16],
    /// Left, right, bottom, top and far sides: (inward normal, distance).
    /// There is no near side: the box is open toward the eye.
    pub planes: [(Vec3, f32); 5],
}

/// The view through `bounds` (low and high corner, in the camera's forward,
/// left and up) from a camera standing at `origin` with `axis` forward, left
/// and up.
pub fn through_box(bounds: [Vec3; 2], axis: [Vec3; 3], origin: Vec3) -> Boxed {
    let [low, high] = bounds;
    // Left/right run along `left`, down/up along `up`; the y and z of the box
    // flip into the screen's x and y (the engine looks down -x).
    let (x_min, x_max) = (low[1], high[1]);
    let (y_min, y_max) = (-high[2], -low[2]);
    let (near, far) = (low[0], high[0]);
    let (w, h, d) = (x_max - x_min, y_max - y_min, far - near);
    #[rustfmt::skip]
    let matrix = [
        2.0 / w, 0.0, 0.0, 0.0,
        0.0, 2.0 / h, 0.0, 0.0,
        0.0, 0.0, -2.0 / d, 0.0,
        (x_max + x_min) / w, (y_max + y_min) / h, -(far + near) / d, 1.0,
    ];
    // A side faces along `axis[i]` (or against it) and passes through the
    // point `along` that way from the camera.
    let side = |i: usize, sign: f32, along: f32| {
        let normal = times(axis[i], sign);
        let on = plus(origin, times(normal, along));
        (normal, dot(on, normal))
    };
    let planes = [
        side(1, 1.0, low[1]),
        side(1, -1.0, -high[1]),
        side(2, 1.0, low[2]),
        side(2, -1.0, -high[2]),
        side(0, -1.0, -high[0]),
    ];
    Boxed { matrix, planes }
}

#[cfg(test)]
mod box_tests {
    use super::*;

    #[test]
    fn unit_box_from_the_origin() {
        let axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let v = through_box([[0.0, -1.0, -1.0], [2.0, 1.0, 1.0]], axis, [0.0; 3]);
        assert_eq!((v.matrix[0], v.matrix[5], v.matrix[10]), (1.0, 1.0, -1.0));
        assert_eq!(v.matrix[14], -1.0);
        assert_eq!(v.planes[0], ([0.0, 1.0, 0.0], -1.0));
        assert_eq!(v.planes[4], ([-1.0, 0.0, 0.0], -2.0));
    }
}

/// How far the depth of a view has to reach: the distance from the eye to the
/// farthest corner of the box the visible surfaces fill (`bounds` is its low
/// and high corner).
///
/// A corner whose distance is not a number never counts as the farthest, so a
/// box with a bad coordinate falls back on the corners that are fine (zero if
/// none is). The squares are summed in single precision; `sqrt` is the
/// platform's single-precision root (the original roots in double and rounds
/// back to single, which is the same number).
pub fn far_clip(bounds: [Vec3; 2], eye: Vec3, sqrt: impl Fn(f32) -> f32) -> f32 {
    // The squared reach along each axis to either end of the box.
    let reach = |axis: usize| bounds.map(|end| (end[axis] - eye[axis]) * (end[axis] - eye[axis]));
    let [x, y, z] = [reach(0), reach(1), reach(2)];
    let mut farthest = 0.0f32;
    for corner in 0..8usize {
        let (x, y, z) = (x[corner & 1], y[corner >> 1 & 1], z[corner >> 2]);
        let distance = x + y + z;
        if distance > farthest {
            farthest = distance;
        }
    }
    sqrt(farthest)
}

/// The way each side of a cube map looks: forward, then the two directions
/// that become right and up in the picture. Light cube maps and probes use
/// the same six, in the order -X, +X, -Y, +Y, -Z, +Z. A side that is not one
/// of them has none.
pub fn cube_face(side: i32) -> Option<[Vec3; 3]> {
    Some(match side {
        0 => [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
        1 => [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
        2 => [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
        3 => [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        4 => [[0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        5 => [[0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        _ => return None,
    })
}

#[cfg(test)]
mod cube_face_tests {
    use super::cube_face;

    #[test]
    fn six_sides_look_along_their_own_axis_and_others_have_none() {
        let looks: [_; 6] = core::array::from_fn(|s| cube_face(s as i32).unwrap()[0]);
        for axis in 0..3 {
            assert!(looks.contains(&core::array::from_fn(|i| if i == axis { 1.0 } else { 0.0 })));
            assert!(looks.contains(&core::array::from_fn(|i| if i == axis {
                -1.0
            } else {
                0.0
            })));
        }
        assert!(cube_face(-1).is_none() && cube_face(6).is_none());
    }
}

#[cfg(test)]
mod far_clip_tests {
    use super::far_clip;

    #[test]
    fn eye_inside_a_box_reaches_the_farthest_corner() {
        let d = far_clip(
            [[-10.0, -10.0, -10.0], [20.0, 10.0, 10.0]],
            [0.0, 0.0, 0.0],
            f32::sqrt,
        );
        assert_eq!(d, (400.0f32 + 100.0 + 100.0).sqrt());
    }

    #[test]
    fn a_bad_coordinate_is_skipped() {
        let d = far_clip([[f32::NAN, 0.0, 0.0], [3.0, 4.0, 0.0]], [0.0; 3], f32::sqrt);
        assert_eq!(d, 5.0);
    }
}
