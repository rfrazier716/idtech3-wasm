//! How much detail a model is drawn with: models made with several levels of
//! detail drop to a coarser one as they get smaller on screen.
//!
//! The size on screen is that of a ball around the frame's bounds (as large as
//! the farthest corner of the box from the model's own origin), stood upright
//! at the model's origin, at its depth along the view.

use crate::vector::{Vec3, dot, square_root};

/// What a view needs to tell how large something looks.
#[derive(Clone, Copy, Debug)]
pub struct Lens {
    pub eye: Vec3,
    /// The direction the view faces, unit length.
    pub forward: Vec3,
    /// Column-major projection of the view (eye space to clip space).
    pub projection: [f32; 16],
}

impl Lens {
    /// The share of half the screen's height a ball of `radius` at `at` covers,
    /// at most 1. Zero means "at or behind the eye": nothing to measure.
    pub fn screen_share(&self, radius: f32, at: Vec3) -> f32 {
        let depth = dot(self.forward, at) - dot(self.forward, self.eye);
        if depth <= 0.0 {
            return 0.0;
        }
        // Eye space looks down -z; the top of the ball is straight up.
        let top = [0.0, radius.abs(), -depth, 1.0];
        let share = self.clip(top, 1) / self.clip(top, 3);
        if share > 1.0 { 1.0 } else { share }
    }

    /// One clip-space coordinate of `p`.
    fn clip(&self, p: [f32; 4], row: usize) -> f32 {
        let m = &self.projection;
        p[0] * m[row] + p[1] * m[4 + row] + p[2] * m[8 + row] + p[3] * m[12 + row]
    }
}

/// The player's settings: how quickly detail drops with size (`r_lodscale`,
/// at most 20 counts) and how many levels coarser to draw (`r_lodbias`).
#[derive(Clone, Copy, Debug)]
pub struct Detail {
    pub scale: f32,
    pub bias: i32,
}

impl Detail {
    /// The level (0 is the finest) for a model with `levels` levels whose
    /// current frame has `bounds`, placed at `at`.
    ///
    /// A model whose ball has no size on screen (zero radius, or touching the
    /// eye plane, like the view weapon) is drawn at the finest level.
    pub fn level(&self, levels: i32, lens: &Lens, bounds: [Vec3; 2], at: Vec3) -> i32 {
        let by_size = if levels < 2 {
            0
        } else {
            let share = lens.screen_share(reach(bounds), at);
            let coarseness = if share != 0.0 {
                let scale = if self.scale > 20.0 { 20.0 } else { self.scale };
                1.0 - share * scale
            } else {
                0.0
            };
            nearest(coarseness * levels as f32).clamp(0, levels - 1)
        };
        // Not `clamp`: with no levels at all the answer is still 0.
        by_size.wrapping_add(self.bias).min(levels - 1).max(0)
    }
}

/// Distance from the origin to the farthest corner of `bounds`.
fn reach(bounds: [Vec3; 2]) -> f32 {
    let corner: Vec3 = core::array::from_fn(|i| {
        let (a, b) = (bounds[0][i].abs(), bounds[1][i].abs());
        if a > b { a } else { b }
    });
    square_root(dot(corner, corner))
}

/// To the nearest integer, ties to even, as the Wasm build's `lrintf` does;
/// out of range saturates and not-a-number is 0, as Wasm's conversion does.
fn nearest(x: f32) -> i32 {
    // `round_ties_even` is not in `core`. Below 2^23, adding 2^23 leaves no
    // room for a fraction, so the addition itself rounds, ties to even.
    const NO_FRACTION: f32 = 8_388_608.0;
    let whole = if x.abs() < NO_FRACTION {
        let shift = NO_FRACTION.copysign(x);
        (x + shift) - shift
    } else {
        x
    };
    whole as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 90 degree view from the origin along +x, near 4, far 4096.
    fn lens() -> Lens {
        let mut projection = [0.0; 16];
        projection[0] = 1.0;
        projection[5] = 1.0;
        projection[10] = -1.002;
        projection[14] = -8.008;
        projection[11] = -1.0;
        Lens {
            eye: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            projection,
        }
    }

    const BOX: [Vec3; 2] = [[-3.0, -4.0, 0.0], [1.0, 2.0, 0.0]];

    #[test]
    fn far_models_are_coarser() {
        let d = Detail {
            scale: 1.0,
            bias: 0,
        };
        let near = d.level(3, &lens(), BOX, [5.1, 0.0, 0.0]);
        let far = d.level(3, &lens(), BOX, [600.0, 0.0, 0.0]);
        assert_eq!((near, far), (0, 2));
    }

    #[test]
    fn behind_the_eye_and_zero_size_are_finest() {
        let d = Detail {
            scale: 1.0,
            bias: 0,
        };
        assert_eq!(d.level(3, &lens(), BOX, [-600.0, 0.0, 0.0]), 0);
        assert_eq!(d.level(3, &lens(), [[0.0; 3]; 2], [600.0, 0.0, 0.0]), 0);
    }

    #[test]
    fn bias_moves_and_stays_in_range() {
        let l = lens();
        assert_eq!(
            Detail {
                scale: 1.0,
                bias: 1
            }
            .level(3, &l, BOX, [5.1, 0.0, 0.0]),
            1
        );
        assert_eq!(
            Detail {
                scale: 1.0,
                bias: 9
            }
            .level(3, &l, BOX, [5.1, 0.0, 0.0]),
            2
        );
        assert_eq!(
            Detail {
                scale: 1.0,
                bias: -9
            }
            .level(3, &l, BOX, [600.0, 0.0, 0.0]),
            0
        );
        assert_eq!(
            Detail {
                scale: 1.0,
                bias: 5
            }
            .level(1, &l, BOX, [5.1, 0.0, 0.0]),
            0
        );
        assert_eq!(
            Detail {
                scale: 1.0,
                bias: 5
            }
            .level(0, &l, BOX, [5.1, 0.0, 0.0]),
            0
        );
    }

    #[test]
    fn rounding_is_to_even() {
        assert_eq!(
            [0.5, 1.5, 2.5, -0.5, f32::NAN, 1e30].map(nearest),
            [0, 2, 2, 0, 0, i32::MAX]
        );
    }
}
