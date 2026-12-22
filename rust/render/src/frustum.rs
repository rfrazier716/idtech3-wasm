//! The planes that bound what a camera sees: left, right, top, bottom, and
//! the far one if the view has a far limit.
//!
//! The opening of the lens (how far it reaches at the projection distance) and
//! the orientation of the camera go in; planes whose normals point into the
//! view's pyramid come out. A stereo view shifts the pyramid's tip sideways.

use crate::vector::{Vec3, dot, plus, square_root, times};

/// One bounding plane: points `p` with `dot(normal, p) >= dist` are inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewPlane {
    pub normal: Vec3,
    pub dist: f32,
    /// Bit `i` set when `normal[i]` is below zero.
    pub signbits: u8,
}

impl ViewPlane {
    fn new(normal: Vec3, tip: Vec3) -> ViewPlane {
        let signbits = (0..3).fold(0, |bits, i| bits | (u8::from(normal[i] < 0.0) << i));
        ViewPlane {
            normal,
            dist: dot(tip, normal),
            signbits,
        }
    }
}

/// How far a lens reaches, at the projection distance `z_proj`.
#[derive(Clone, Copy, Debug)]
pub struct Opening {
    pub x_min: f32,
    pub x_max: f32,
    pub y_max: f32,
    pub z_proj: f32,
}

/// `forward` scaled by `forward_part`, plus `side` scaled by `side_part`.
fn lean(forward: Vec3, forward_part: f32, side: Vec3, side_part: f32) -> Vec3 {
    plus(times(forward, forward_part), times(side, side_part))
}

fn slope(rise: f32, run: f32) -> (f32, f32) {
    let length = square_root(rise * rise + run * run);
    (rise / length, run / length)
}

/// The four side planes, then the far plane when `z_far` is not zero.
/// `axis` is the camera's forward, left and up. `stereo` shifts the tip of the
/// pyramid along the left axis.
pub fn bounding_planes(
    origin: Vec3,
    axis: [Vec3; 3],
    lens: Opening,
    z_far: f32,
    stereo: f32,
) -> ([ViewPlane; 4], Option<ViewPlane>) {
    let Opening {
        x_min,
        x_max,
        y_max,
        z_proj,
    } = lens;
    let [forward, left, up] = axis;

    let (tip, sides) = if stereo == 0.0 && x_min == -x_max {
        // Symmetric: one slope serves both sides.
        let (opp, adj) = slope(x_max, z_proj);
        (
            origin,
            [
                lean(forward, opp, left, adj),
                lean(forward, opp, left, -adj),
            ],
        )
    } else {
        // The lens is off center, or the eye moved: each side has its own slope.
        let tip = plus(origin, times(left, stereo));
        let (opp, adj) = slope(x_max + stereo, z_proj);
        let right = lean(forward, opp, left, adj);
        let run = x_min + stereo;
        let length = square_root(run * run + z_proj * z_proj);
        let far_side = plus(times(forward, -run / length), times(left, -z_proj / length));
        (tip, [right, far_side])
    };

    let (opp, adj) = slope(y_max, z_proj);
    let planes = [
        sides[0],
        sides[1],
        lean(forward, opp, up, adj),
        lean(forward, opp, up, -adj),
    ]
    .map(|normal| ViewPlane::new(normal, tip));

    let far = (z_far != 0.0).then(|| {
        let point = plus(tip, times(forward, z_far));
        ViewPlane::new(times(forward, -1.0), point)
    });
    (planes, far)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_down_x() {
        let axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let lens = Opening {
            x_min: -1.0,
            x_max: 1.0,
            y_max: 1.0,
            z_proj: 1.0,
        };
        let (sides, far) = bounding_planes([10.0, 0.0, 0.0], axis, lens, 100.0, 0.0);
        assert_eq!(sides[0].signbits, 0);
        assert_eq!(sides[1].signbits, 0b010);
        assert!(sides[0].normal[0] > 0.7 && sides[0].normal[1] > 0.7);
        assert_eq!(far.unwrap().dist, -110.0);
        assert!(bounding_planes([0.0; 3], axis, lens, 0.0, 0.0).1.is_none());
    }

    #[test]
    fn stereo_moves_the_tip() {
        let axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let lens = Opening {
            x_min: -1.0,
            x_max: 1.0,
            y_max: 1.0,
            z_proj: 1.0,
        };
        let (a, _) = bounding_planes([0.0; 3], axis, lens, 0.0, 0.0);
        let (b, _) = bounding_planes([0.0; 3], axis, lens, 0.0, 0.5);
        assert_ne!(a[0].dist, b[0].dist);
    }
}
