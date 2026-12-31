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
        let _ = (mins, maxs);
        todo!("fill: clamp origin into the box per axis, compare squared distance with radius^2")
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
        let _ = (mins, maxs);
        todo!(
            "fill: grow the box by radius, slab-test the segment; zero-length axis is an \
             inside-the-slab test, no division by zero"
        )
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
        let _ = (mins, maxs);
        todo!("fill: None admits all, otherwise the filter's admits")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: RangeFilter"]
    fn range_admits_box_inside_touching_and_rejects_beyond() {
        // Box containing origin, box exactly radius away, box just past.
        todo!()
    }

    #[test]
    #[ignore = "fill: RangeFilter"]
    fn range_measures_to_nearest_box_point_not_center() {
        todo!()
    }

    #[test]
    #[ignore = "fill: CorridorFilter"]
    fn corridor_admits_box_on_the_ray_and_within_radius() {
        todo!()
    }

    #[test]
    #[ignore = "fill: CorridorFilter"]
    fn corridor_rejects_box_beside_behind_and_beyond_the_segment() {
        // Off to the side past radius, behind start, past end.
        todo!()
    }

    #[test]
    #[ignore = "fill: CorridorFilter"]
    fn corridor_axis_parallel_and_zero_length_segments() {
        todo!()
    }

    #[test]
    #[ignore = "fill: CorridorFilter"]
    fn corridor_is_conservative_against_a_true_capsule() {
        // Sampled boxes the radius-r capsule touches are always admitted.
        todo!()
    }

    #[test]
    #[ignore = "fill: Cull"]
    fn cull_none_admits_everything() {
        todo!()
    }
}
