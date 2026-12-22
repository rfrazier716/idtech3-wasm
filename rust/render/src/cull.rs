//! Whether a model or a box in the scene is inside the view's pyramid.
//!
//! Planes, an orientation and bounds go in; one of three answers comes out.
//! The model rule: a bounding ball is asked first, for the frame shown and the
//! one it blends from, unless the model is scaled; if the balls disagree, or
//! are clipped, the box that holds both frames decides.
use crate::decal::Plane;
use crate::vector::Vec3;
use crate::world::box_side;

/// Where something is relative to the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    /// Entirely inside the pyramid.
    In,
    /// Crosses at least one plane.
    Clip,
    /// Entirely outside one plane.
    Out,
}

/// The view's pyramid and the switch that turns culling off.
#[derive(Clone, Copy, Debug)]
pub struct Frustum<'a> {
    /// Left, right, bottom, top, then far when used.
    pub planes: &'a [Plane],
    pub no_cull: bool,
}

/// Where a model sits: local points go to world as `origin + sum(axis[i] * p[i])`.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub origin: Vec3,
    pub axis: [Vec3; 3],
}

impl Pose {
    pub fn to_world(&self, p: Vec3) -> Vec3 {
        let a = &self.axis;
        [0, 1, 2].map(|i| p[0] * a[0][i] + p[1] * a[1][i] + p[2] * a[2][i] + self.origin[i])
    }
}

/// One frame of a model: bounds, and a ball around `center`.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub bounds: [Vec3; 2],
    pub center: Vec3,
    pub radius: f32,
}

impl Frustum<'_> {
    pub fn ball(&self, at: Vec3, radius: f32) -> Cull {
        if self.no_cull {
            return Cull::Clip;
        }
        let mut near = false;
        for p in self.planes {
            let d = at[0] * p.normal[0] + at[1] * p.normal[1] + at[2] * p.normal[2] - p.dist;
            if d < -radius {
                return Cull::Out;
            }
            near |= d <= radius;
        }
        if near { Cull::Clip } else { Cull::In }
    }

    /// A box in world space.
    pub fn world_box(&self, bounds: [Vec3; 2]) -> Cull {
        let mut any_clip = false;
        for p in self.planes {
            match box_side(p, bounds[0], bounds[1]) {
                2 => return Cull::Out,
                3 => any_clip = true,
                _ => {}
            }
        }
        if any_clip { Cull::Clip } else { Cull::In }
    }

    /// A box in the model's space: the world box around its eight corners.
    pub fn local_box(&self, pose: &Pose, local: [Vec3; 2]) -> Cull {
        if self.no_cull {
            return Cull::Clip;
        }
        // C's ClearBounds starts here, and a point beyond it does not widen the box.
        let mut world = [[99999.0; 3], [-99999.0; 3]];
        for j in 0..8 {
            let corner = [
                local[j & 1][0],
                local[(j >> 1) & 1][1],
                local[(j >> 2) & 1][2],
            ];
            let w = pose.to_world(corner);
            for i in 0..3 {
                if w[i] < world[0][i] {
                    world[0][i] = w[i];
                }
                if w[i] > world[1][i] {
                    world[1][i] = w[i];
                }
            }
        }
        self.world_box(world)
    }

    /// A model between two frames. `scaled` models (axes not unit length)
    /// skip the ball, as their radius is wrong.
    pub fn model(&self, pose: &Pose, new: &Frame, old: &Frame, same: bool, scaled: bool) -> Cull {
        self.model_staged(pose, new, old, same, scaled).0
    }

    /// As `model`, and which test decided (statistics are kept by the caller).
    pub fn model_staged(
        &self,
        pose: &Pose,
        new: &Frame,
        old: &Frame,
        same: bool,
        scaled: bool,
    ) -> (Cull, Stage) {
        let mut stage = Stage::Box;
        if !scaled {
            let ask = |f: &Frame| self.ball(pose.to_world(f.center), f.radius);
            let a = ask(new);
            let b = if same { a } else { ask(old) };
            if a == b && a != Cull::Clip {
                return (a, Stage::Ball);
            }
            if a == b {
                stage = Stage::ClippedBall;
            }
        }
        let mut bounds = [[0.0; 3]; 2];
        for i in 0..3 {
            bounds[0][i] = if old.bounds[0][i] < new.bounds[0][i] {
                old.bounds[0][i]
            } else {
                new.bounds[0][i]
            };
            bounds[1][i] = if old.bounds[1][i] > new.bounds[1][i] {
                old.bounds[1][i]
            } else {
                new.bounds[1][i]
            };
        }
        (self.local_box(pose, bounds), stage)
    }
}

/// Which test of `Frustum::model_staged` gave the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Both balls agreed on In or Out.
    Ball,
    /// Both balls agreed on Clip; the box decided.
    ClippedBall,
    /// The box decided (balls disagreed, or the model is scaled).
    Box,
}

#[cfg(test)]
mod tests {
    use super::*;

    // A box-shaped view: x, y, z each within [-10, 10].
    fn planes() -> [Plane; 4] {
        [
            Plane {
                normal: [1.0, 0.0, 0.0],
                dist: -10.0,
            },
            Plane {
                normal: [-1.0, 0.0, 0.0],
                dist: -10.0,
            },
            Plane {
                normal: [0.0, 1.0, 0.0],
                dist: -10.0,
            },
            Plane {
                normal: [0.0, -1.0, 0.0],
                dist: -10.0,
            },
        ]
    }
    const AT: Pose = Pose {
        origin: [0.0; 3],
        axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };

    #[test]
    fn balls_and_boxes() {
        let p = planes();
        let f = Frustum {
            planes: &p,
            no_cull: false,
        };
        assert_eq!(f.ball([0.0; 3], 1.0), Cull::In);
        assert_eq!(f.ball([10.0, 0.0, 0.0], 1.0), Cull::Clip);
        assert_eq!(f.ball([20.0, 0.0, 0.0], 1.0), Cull::Out);
        assert_eq!(f.local_box(&AT, [[-1.0; 3], [1.0; 3]]), Cull::In);
        assert_eq!(f.local_box(&AT, [[9.0; 3], [11.0; 3]]), Cull::Clip);
        assert_eq!(f.local_box(&AT, [[11.0; 3], [12.0; 3]]), Cull::Out);
        let off = Frustum {
            planes: &p,
            no_cull: true,
        };
        assert_eq!(off.ball([99.0; 3], 1.0), Cull::Clip);
        assert_eq!(off.local_box(&AT, [[99.0; 3], [100.0; 3]]), Cull::Clip);
    }

    #[test]
    fn model_frames_decide_together() {
        let p = planes();
        let f = Frustum {
            planes: &p,
            no_cull: false,
        };
        let inside = Frame {
            bounds: [[-1.0; 3], [1.0; 3]],
            center: [0.0; 3],
            radius: 2.0,
        };
        let outside = Frame {
            bounds: [[30.0; 3], [31.0; 3]],
            center: [30.0; 3],
            radius: 2.0,
        };
        assert_eq!(f.model(&AT, &inside, &inside, true, false), Cull::In);
        assert_eq!(f.model(&AT, &outside, &outside, false, false), Cull::Out);
        // balls disagree: the box around both frames reaches out and in
        assert_eq!(f.model(&AT, &inside, &outside, false, false), Cull::Clip);
        // scaled: no ball, the box alone says the same
        assert_eq!(f.model(&AT, &inside, &inside, true, true), Cull::In);
    }
}
