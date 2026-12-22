//! Portals and mirrors: where the view on the other side of a portal surface
//! stands. A portal surface is a flat piece of the world; a portal entity
//! near it says where the camera is (a teleporter's far end) or, when its
//! two origins are the same, that the surface is a mirror.
//!
//! Arithmetic keeps the precision of the C it answers to, bit for bit.

use crate::vector::{Vec3, cross, dot, minus, plus, square_root, times};

/// A plane: points `p` with `dot(normal, p) == dist`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flat {
    pub normal: Vec3,
    pub dist: f32,
}

/// Where something stands: a point and three axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stance {
    pub origin: Vec3,
    pub axes: [Vec3; 3],
}

/// A portal entity as the scene lists it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beacon {
    pub origin: Vec3,
    /// The camera's place (the far end), or `origin` again for a mirror.
    pub far_origin: Vec3,
    pub axes: [Vec3; 3],
    /// Nonzero: the camera turns about its own forward direction.
    pub spins: i32,
    /// With `spins`: degrees a second (zero: a slow sway instead).
    pub speed: i32,
    /// A fixed turn in degrees, or the centre of the sway.
    pub turn: i32,
}

/// What a view through a portal surface looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Through {
    /// The surface's own stance (its normal first).
    pub surface: Stance,
    /// The camera's stance, meaningful when a portal entity was found.
    pub camera: Stance,
    /// Where visibility is taken from; unchanged when no entity was found.
    pub sees_from: Option<Vec3>,
    /// A mirror, not a portal to somewhere else.
    pub mirror: bool,
    /// A portal entity was found; without one nothing is drawn.
    pub found: bool,
}

/// Sine and cosine of an angle in radians, in double precision (the
/// platform's functions, so results round as the renderer's do).
pub type Trig<'a> = &'a dyn Fn(f64) -> (f64, f64);

/// Length one; a vector of no length is left alone.
fn length_one(v: Vec3) -> Vec3 {
    let squared = dot(v, v);
    if squared == 0.0 {
        v
    } else {
        times(v, 1.0 / square_root(squared))
    }
}

/// Some direction at a right angle to `src`, which has length one: the
/// axis it points least along, projected off and straightened.
pub fn perpendicular(src: Vec3) -> Vec3 {
    let mut least = 1.0f32;
    let mut at = 0;
    for (i, c) in src.iter().enumerate() {
        if f64::from(c.abs()) < f64::from(least) {
            at = i;
            least = c.abs();
        }
    }
    let mut axis = [0.0f32; 3];
    axis[at] = 1.0;
    let inverse = 1.0 / dot(src, src);
    let d = dot(src, axis) * inverse;
    let n = times(src, inverse);
    length_one([axis[0] - d * n[0], axis[1] - d * n[1], axis[2] - d * n[2]])
}

type Matrix = [[f32; 3]; 3];

fn product(a: &Matrix, b: &Matrix) -> Matrix {
    core::array::from_fn(|i| {
        core::array::from_fn(|j| a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j])
    })
}

/// `point` turned `degrees` about the direction `dir`.
pub fn turned(dir: Vec3, point: Vec3, degrees: f32, trig: Trig) -> Vec3 {
    let right = perpendicular(dir);
    let up = cross(right, dir);
    let m: Matrix = core::array::from_fn(|r| [right[r], up[r], dir[r]]);
    let im: Matrix = core::array::from_fn(|r| core::array::from_fn(|c| m[c][r]));
    let rad = ((f64::from(degrees) * core::f64::consts::PI) / 180.0) as f32;
    let (s, c) = trig(f64::from(rad));
    let (s, c) = (s as f32, c as f32);
    let mut zrot: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    zrot[0][0] = c;
    zrot[0][1] = s;
    zrot[1][0] = -(s);
    zrot[1][1] = c;
    let rot = product(&product(&m, &zrot), &im);
    core::array::from_fn(|i| rot[i][0] * point[0] + rot[i][1] * point[1] + rot[i][2] * point[2])
}

/// The view through the portal surface lying in plane `moved` (its place in
/// the world); `first` is the same plane before the surface's entity moved
/// it, which is what portal entities are matched against. `time` is the
/// scene's clock in milliseconds. `beacons` are the scene's portal entities.
pub fn look_through(
    first: Flat,
    moved: Flat,
    beacons: impl IntoIterator<Item = Beacon>,
    time: i32,
    trig: Trig,
) -> Through {
    let mut out = Through::default();
    let forward = moved.normal;
    let side = perpendicular(forward);
    out.surface.axes = [forward, side, cross(forward, side)];
    for e in beacons {
        let d = dot(e.origin, first.normal) - first.dist;
        if d > 64.0 || d < -64.0 {
            continue;
        }
        out.sees_from = Some(e.far_origin);
        out.found = true;
        if e.far_origin == e.origin {
            out.surface.origin = times(moved.normal, moved.dist);
            out.camera.origin = out.surface.origin;
            let [a0, a1, a2] = out.surface.axes;
            out.camera.axes = [minus([0.0; 3], a0), a1, a2];
            out.mirror = true;
            return out;
        }
        // Project the origin onto the surface to get a point to rotate about.
        let d = dot(e.origin, moved.normal) - moved.dist;
        out.surface.origin = plus(e.origin, times(forward, -d));
        out.camera.origin = e.far_origin;
        let mut axes = e.axes;
        axes[0] = minus([0.0; 3], axes[0]);
        axes[1] = minus([0.0; 3], axes[1]);
        let mut turn_by = None;
        if e.spins != 0 {
            turn_by = Some(if e.speed != 0 {
                // continuous rotation
                (time as f32 / 1000.0) * e.speed as f32
            } else {
                // swaying, with the fixed turn as its offset
                let s = trig(f64::from(time as f32 * 0.003)).0 as f32;
                e.turn as f32 + s * 4.0
            });
        } else if e.turn != 0 {
            turn_by = Some(e.turn as f32);
        }
        if let Some(degrees) = turn_by {
            axes[1] = turned(axes[0], axes[1], degrees, trig);
            axes[2] = cross(axes[0], axes[1]);
        }
        out.camera.axes = axes;
        out.mirror = false;
        return out;
    }
    out.found = false;
    out
}

/// The viewer's stance seen from the far side of a portal or mirror: the
/// eye and each of its axes are taken from the `surface` stance to the same
/// place in the `camera` stance. Also the plane the new view must not draw
/// in front of (the camera's front, facing away).
pub fn carried(eye: Stance, surface: Stance, camera: Stance) -> (Stance, Flat) {
    // Coordinates along the surface's axes, laid out along the camera's.
    // Sums start from a positive zero, as the accumulation always has.
    let along = |v: Vec3| {
        (0..3).fold([0.0f32; 3], |sum, i| {
            plus(sum, times(camera.axes[i], dot(v, surface.axes[i])))
        })
    };
    let origin = plus(along(minus(eye.origin, surface.origin)), camera.origin);
    let normal = minus([0.0; 3], camera.axes[0]);
    let portal = Flat {
        normal,
        dist: dot(camera.origin, normal),
    };
    (
        Stance {
            origin,
            axes: eye.axes.map(along),
        },
        portal,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trig(a: f64) -> (f64, f64) {
        (a.sin(), a.cos())
    }

    #[test]
    fn carry_through_identical_stances_changes_nothing() {
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let s = Stance {
            origin: [1.0, 2.0, 3.0],
            axes: id,
        };
        let eye = Stance {
            origin: [5.0, 6.0, 7.0],
            axes: id,
        };
        let (out, plane) = carried(eye, s, s);
        assert_eq!(out, eye);
        assert_eq!(
            plane,
            Flat {
                normal: [-1.0, 0.0, 0.0],
                dist: -1.0
            }
        );
    }

    #[test]
    fn mirror_when_origins_agree() {
        let plane = Flat {
            normal: [1.0, 0.0, 0.0],
            dist: 10.0,
        };
        let b = Beacon {
            origin: [10.0, 5.0, 5.0],
            far_origin: [10.0, 5.0, 5.0],
            ..Beacon::default()
        };
        let v = look_through(plane, plane, [b], 0, &trig);
        assert!(v.found && v.mirror);
        assert_eq!(v.camera.axes[0], [-1.0, 0.0, 0.0]);
        assert_eq!(v.surface.origin, [10.0, 0.0, 0.0]);
    }

    #[test]
    fn far_beacons_are_skipped() {
        let plane = Flat {
            normal: [1.0, 0.0, 0.0],
            dist: 10.0,
        };
        let b = Beacon {
            origin: [100.0, 0.0, 0.0],
            far_origin: [1.0; 3],
            ..Beacon::default()
        };
        assert!(!look_through(plane, plane, [b], 0, &trig).found);
    }
}
