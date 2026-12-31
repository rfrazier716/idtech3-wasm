//! Culling: which candidates are near enough to a shot to be worth
//! rewinding.
//!
//! Inputs: the game describes the shot ([`Cull`]); the crate tests the
//! candidate's rewound sample, bounded by the game through
//! [`Bounded::bounds`]. It is the rewound sample, not the present one,
//! because that is where the shot will be traced against (Tremulous
//! culls on the unlagged origin the same way). A candidate the filter
//! rejects is not touched: no backup, no `apply`, no `restore`, and it
//! stays at its present state for the query.
//!
//! Both filters are conservative: they test the bounds box against a
//! range or corridor grown by a radius and never reject a target whose
//! bounds the true sphere or capsule touches. They may admit a target
//! slightly outside it near box corners; the game's trace decides hits,
//! culling only saves rewinds. No square roots: distances compare
//! squared, the corridor is a slab test.

use crate::Vec3;

/// A sample's world-space bounds for culling, as `(mins, maxs)`
/// absolute (stock: `origin + mins`, `origin + maxs`). A posed-hitbox
/// game returns a box holding every hit shape of the pose.
pub trait Bounded {
    fn bounds(&self) -> (Vec3, Vec3);
}

/// Targets whose bounds come within `radius` of `origin`
/// (Tremulous's weapon range test; a shotgun's spread cone fits in the
/// range of its farthest pellet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeFilter {
    pub origin: Vec3,
    pub radius: f32,
}

impl RangeFilter {
    /// Whether the box is within `radius` of `origin`: squared distance
    /// from `origin` to the nearest point of the box `<= radius^2`.
    pub fn admits(&self, mins: Vec3, maxs: Vec3) -> bool {
        let mut dist_sq = 0.0f32;
        for axis in 0..3 {
            let nearest = self.origin[axis].clamp(mins[axis], maxs[axis]);
            let d = self.origin[axis] - nearest;
            dist_sq += d * d;
        }
        dist_sq <= self.radius * self.radius
    }
}

/// Targets whose bounds come within `radius` of the segment
/// `start..end` (a hitscan ray; `radius` is the game's slack for trace
/// hull size or spread at the far end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CorridorFilter {
    pub start: Vec3,
    pub end: Vec3,
    pub radius: f32,
}

impl CorridorFilter {
    /// Whether the segment touches the box grown by `radius` on every
    /// side (slab test; a zero-length segment is a point test).
    pub fn admits(&self, mins: Vec3, maxs: Vec3) -> bool {
        let mut t_min = 0.0f32;
        let mut t_max = 1.0f32;
        for axis in 0..3 {
            let lo = mins[axis] - self.radius;
            let hi = maxs[axis] + self.radius;
            let dir = self.end[axis] - self.start[axis];
            if dir == 0.0 {
                if self.start[axis] < lo || self.start[axis] > hi {
                    return false;
                }
                continue;
            }
            let inv = 1.0 / dir;
            let mut t0 = (lo - self.start[axis]) * inv;
            let mut t1 = (hi - self.start[axis]) * inv;
            if t0 > t1 {
                core::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_min > t_max {
                return false;
            }
        }
        true
    }
}

/// How a rewind culls its candidates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cull {
    /// Rewind every candidate that has history.
    None,
    Range(RangeFilter),
    Corridor(CorridorFilter),
}

impl Cull {
    /// Whether a sample with these bounds is rewound.
    pub fn admits(&self, mins: Vec3, maxs: Vec3) -> bool {
        match self {
            Cull::None => true,
            Cull::Range(filter) => filter.admits(mins, maxs),
            Cull::Corridor(filter) => filter.admits(mins, maxs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_at(x: f32, y: f32, z: f32, half: f32) -> (Vec3, Vec3) {
        (
            [x - half, y - half, z - half],
            [x + half, y + half, z + half],
        )
    }

    #[test]
    fn range_admits_box_inside_touching_and_rejects_beyond() {
        // Box containing origin, box exactly radius away, box just past.
        let filter = RangeFilter {
            origin: [0.0, 0.0, 0.0],
            radius: 100.0,
        };
        let (mins, maxs) = box_at(0.0, 0.0, 0.0, 10.0);
        assert!(filter.admits(mins, maxs));
        // Nearest point exactly 100 away on +x.
        let (mins, maxs) = box_at(110.0, 0.0, 0.0, 10.0);
        assert!(filter.admits(mins, maxs));
        let (mins, maxs) = box_at(110.5, 0.0, 0.0, 10.0);
        assert!(!filter.admits(mins, maxs));
        // Diagonal: nearest corner at (60, 80, 0), distance exactly 100.
        assert!(filter.admits([60.0, 80.0, -1.0], [70.0, 90.0, 1.0]));
        assert!(!filter.admits([61.0, 80.0, -1.0], [70.0, 90.0, 1.0]));
    }

    #[test]
    fn range_measures_to_nearest_box_point_not_center() {
        let filter = RangeFilter {
            origin: [0.0, 0.0, 0.0],
            radius: 50.0,
        };
        // Center 200 away, but the long box reaches to x = 40.
        assert!(filter.admits([40.0, -5.0, -5.0], [360.0, 5.0, 5.0]));
        assert!(!filter.admits([51.0, -5.0, -5.0], [360.0, 5.0, 5.0]));
    }

    #[test]
    fn corridor_admits_box_on_the_ray_and_within_radius() {
        let filter = CorridorFilter {
            start: [0.0, 0.0, 0.0],
            end: [1000.0, 0.0, 0.0],
            radius: 16.0,
        };
        let (mins, maxs) = box_at(500.0, 0.0, 0.0, 10.0);
        assert!(filter.admits(mins, maxs));
        // Box edge 16 from the ray: grown box just touches it.
        let (mins, maxs) = box_at(500.0, 26.0, 0.0, 10.0);
        assert!(filter.admits(mins, maxs));
        let (mins, maxs) = box_at(500.0, 26.5, 0.0, 10.0);
        assert!(!filter.admits(mins, maxs));
        // Diagonal ray through a box.
        let diag = CorridorFilter {
            start: [0.0, 0.0, 0.0],
            end: [100.0, 100.0, 100.0],
            radius: 0.0,
        };
        let (mins, maxs) = box_at(50.0, 50.0, 50.0, 5.0);
        assert!(diag.admits(mins, maxs));
    }

    #[test]
    fn corridor_rejects_box_beside_behind_and_beyond_the_segment() {
        // Off to the side past radius, behind start, past end.
        let filter = CorridorFilter {
            start: [0.0, 0.0, 0.0],
            end: [1000.0, 0.0, 0.0],
            radius: 16.0,
        };
        let (mins, maxs) = box_at(500.0, 200.0, 0.0, 10.0);
        assert!(!filter.admits(mins, maxs));
        let (mins, maxs) = box_at(-100.0, 0.0, 0.0, 10.0);
        assert!(!filter.admits(mins, maxs));
        let (mins, maxs) = box_at(1100.0, 0.0, 0.0, 10.0);
        assert!(!filter.admits(mins, maxs));
        // Within radius past the end cap: the grown box admits it
        // (conservative at the caps, by design).
        let (mins, maxs) = box_at(1020.0, 0.0, 0.0, 10.0);
        assert!(filter.admits(mins, maxs));
    }

    #[test]
    fn corridor_axis_parallel_and_zero_length_segments() {
        // Parallel to y, offset in x inside / outside the slab.
        let filter = CorridorFilter {
            start: [0.0, -100.0, 0.0],
            end: [0.0, 100.0, 0.0],
            radius: 0.0,
        };
        let (mins, maxs) = box_at(5.0, 0.0, 0.0, 10.0);
        assert!(filter.admits(mins, maxs));
        let (mins, maxs) = box_at(15.0, 0.0, 0.0, 10.0);
        assert!(!filter.admits(mins, maxs));
        // Zero-length segment is a point test against the grown box.
        let point = CorridorFilter {
            start: [10.0, 10.0, 10.0],
            end: [10.0, 10.0, 10.0],
            radius: 5.0,
        };
        let (mins, maxs) = box_at(20.0, 10.0, 10.0, 5.0);
        assert!(point.admits(mins, maxs));
        let (mins, maxs) = box_at(21.0, 10.0, 10.0, 5.0);
        assert!(!point.admits(mins, maxs));
    }

    #[test]
    fn corridor_is_conservative_against_a_true_capsule() {
        // Sampled boxes the radius-r capsule touches are always admitted.
        let start = [0.0f32, 0.0, 0.0];
        let end = [300.0f32, 120.0, -60.0];
        let radius = 24.0f32;
        let filter = CorridorFilter { start, end, radius };
        // Deterministic LCG sampling points near the segment; each box
        // contains a point within radius of the segment, so the true
        // capsule touches the box and the filter must admit it.
        let mut seed = 0x1234_5678u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..512 {
            let t = next();
            let mut point = [0.0f32; 3];
            for ((coord, &s), &e) in point.iter_mut().zip(&start).zip(&end) {
                *coord = s + t * (e - s);
            }
            // Offset by less than radius in a random direction-ish way:
            // per-axis offsets scaled so the length stays under radius.
            let scale = radius * 0.5;
            for coord in &mut point {
                *coord += (next() * 2.0 - 1.0) * scale;
            }
            let half = 1.0 + next() * 20.0;
            let (mins, maxs) = box_at(point[0], point[1], point[2], half);
            assert!(filter.admits(mins, maxs), "point {point:?} half {half}");
        }
    }

    #[test]
    fn cull_none_admits_everything() {
        assert!(Cull::None.admits([1.0e9; 3], [1.0e9; 3]));
        let range = Cull::Range(RangeFilter {
            origin: [0.0; 3],
            radius: 1.0,
        });
        assert!(!range.admits([100.0; 3], [110.0; 3]));
        let corridor = Cull::Corridor(CorridorFilter {
            start: [0.0; 3],
            end: [10.0, 0.0, 0.0],
            radius: 0.0,
        });
        assert!(corridor.admits([5.0, -1.0, -1.0], [6.0, 1.0, 1.0]));
    }
}
