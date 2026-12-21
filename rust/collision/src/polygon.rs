//! Convex polygons, cut out of a plane by other planes.
use alloc::vec;
use alloc::vec::Vec;

use crate::vector::{Bounds, Vec3};

/// No map is larger in any direction.
pub const MAP_EXTENT: f32 = 65535.0;

/// Points this close to a plane are on it.
const ON_PLANE: f32 = 0.1;

/// All points `p` with `p · normal = dist`. In front is where it is larger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
}

impl Plane {
    /// Through three points. None if they are on one line.
    pub fn through(a: Vec3, b: Vec3, c: Vec3) -> Option<Self> {
        let (normal, length) = (c - a).cross(b - a).normalized();
        (length != 0.0).then(|| Self {
            normal,
            dist: a.dot(normal),
        })
    }

    pub fn flipped(self) -> Self {
        Self {
            normal: -self.normal,
            dist: -self.dist,
        }
    }

    pub fn distance(&self, point: Vec3) -> f32 {
        point.dot(self.normal) - self.dist
    }
}

#[derive(Clone)]
pub struct Polygon {
    pub points: Vec<Vec3>,
}

impl Polygon {
    /// All of the plane that a map can reach.
    pub fn covering(plane: &Plane) -> Self {
        let Plane { normal, dist } = *plane;
        let size = normal.0.map(f32::abs);
        let steep = size[2] > size[0] && size[2] > size[1];
        let up = Vec3::unit(if steep { 0 } else { 2 }, 1.0);
        let (up, _) = up.along(normal, -up.dot(normal)).normalized();
        let right = up.cross(normal) * MAP_EXTENT;
        let up = up * MAP_EXTENT;
        let middle = normal * dist;
        Self {
            points: vec![
                middle - right + up,
                middle + right + up,
                middle + right - up,
                middle - right - up,
            ],
        }
    }

    /// The part in front of the plane. None if nothing is.
    pub fn in_front_of(self, plane: &Plane) -> Option<Self> {
        #[derive(Clone, Copy, PartialEq)]
        enum Side {
            Front,
            Back,
            On,
        }
        let sides: Vec<(f32, Side)> = self
            .points
            .iter()
            .map(|&point| {
                let distance = plane.distance(point);
                let side = match distance {
                    d if d > ON_PLANE => Side::Front,
                    d if d < -ON_PLANE => Side::Back,
                    _ => Side::On,
                };
                (distance, side)
            })
            .collect();
        if !sides.iter().any(|&(_, side)| side == Side::Front) {
            return None;
        }
        if !sides.iter().any(|&(_, side)| side == Side::Back) {
            return Some(self);
        }

        let mut points = Vec::with_capacity(self.points.len() + 4);
        for (i, &point) in self.points.iter().enumerate() {
            let following = (i + 1) % self.points.len();
            let ((distance, side), (next_distance, next_side)) = (sides[i], sides[following]);
            if side != Side::Back {
                points.push(point);
            }
            if side != Side::On && next_side != Side::On && side != next_side {
                let fraction = distance / (distance - next_distance);
                let between = point.toward(self.points[following], fraction);
                // Exact where the plane says where it is.
                points.push(between.zip(plane.normal, |value, normal| match normal {
                    1.0 => plane.dist,
                    -1.0 => -plane.dist,
                    _ => value,
                }));
            }
        }
        Some(Self { points })
    }

    /// None if it has no points.
    pub fn bounds(&self) -> Option<Bounds> {
        Bounds::around(self.points.iter().copied())
    }
}
