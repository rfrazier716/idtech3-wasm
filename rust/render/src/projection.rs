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

use crate::vector::{Vec3, dot};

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
