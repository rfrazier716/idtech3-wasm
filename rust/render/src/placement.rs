//! Where a model sits in a view: the matrices that carry its own space to the
//! eye's, and where the viewer stands in the model's own space.

use crate::vector::{Vec3, dot, minus, square_root};

/// A thing in the world: its position and the three directions of its own
/// axes (rows), which need not have length one when the model is scaled.
#[derive(Clone, Copy, Debug)]
pub struct Entity {
    pub origin: Vec3,
    pub axes: [Vec3; 3],
    /// Axes were scaled: the viewer's distance is divided by the first one's
    /// length (only the first, as the models of the game scale evenly).
    pub scaled: bool,
}

/// What an entity looks like from a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    /// Model space to the eye's, as OpenGL takes it.
    pub to_eye: [f32; 16],
    /// Model space to world space.
    pub to_world: [f32; 16],
    pub viewer: Vec3,
}

impl Entity {
    /// `world_to_eye` is the view's own matrix, `eye` where the viewer stands
    /// in the world.
    pub fn seen_from(&self, world_to_eye: &[f32; 16], eye: Vec3) -> Seat {
        let [x, y, z] = self.axes;
        let o = self.origin;
        // Laid out as C fills it: axes first, the position in the last four.
        #[rustfmt::skip]
        let to_world = [
            x[0], x[1], x[2], 0.0,
            y[0], y[1], y[2], 0.0,
            z[0], z[1], z[2], 0.0,
            o[0], o[1], o[2], 1.0,
        ];
        let gap = minus(eye, o);
        let shrink = if self.scaled {
            let length = square_root(dot(x, x));
            if length == 0.0 { 0.0 } else { 1.0 / length }
        } else {
            1.0
        };
        Seat {
            to_eye: multiply(&to_world, world_to_eye),
            to_world,
            viewer: [
                dot(gap, x) * shrink,
                dot(gap, y) * shrink,
                dot(gap, z) * shrink,
            ],
        }
    }
}

/// `a` then `b`, in the order of the sums the renderer has always used, which
/// the rounding of every picture depends on.
pub fn multiply(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    core::array::from_fn(|n| {
        let (i, j) = (n / 4, n % 4);
        a[i * 4] * b[j]
            + a[i * 4 + 1] * b[4 + j]
            + a[i * 4 + 2] * b[8 + j]
            + a[i * 4 + 3] * b[12 + j]
    })
}

/// Our axes (looking down x, y to the left, z up) to OpenGL's (looking down -z).
#[rustfmt::skip]
const FLIP: [f32; 16] = [
    0.0, 0.0, -1.0, 0.0,
    -1.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// The camera of a view: where it stands and which way its three axes point.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub origin: Vec3,
    pub axes: [Vec3; 3],
}

impl Camera {
    /// World space to the eye's, as OpenGL takes it. The position's entries
    /// are summed in the order the renderer always has, the picture's
    /// rounding depends on it.
    pub fn world_to_eye(&self) -> [f32; 16] {
        let [x, y, z] = self.axes;
        let o = self.origin;
        let back = |a: Vec3| -o[0] * a[0] + -o[1] * a[1] + -o[2] * a[2];
        #[rustfmt::skip]
        let seen = [
            x[0], y[0], z[0], 0.0,
            x[1], y[1], z[1], 0.0,
            x[2], y[2], z[2], 0.0,
            back(x), back(y), back(z), 1.0,
        ];
        multiply(&seen, &FLIP)
    }
}
