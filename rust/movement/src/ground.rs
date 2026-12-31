//! Ground contact: is the body standing on something, and can it walk
//! on it.

use contracts::{EntityNum, TraceResult};

use crate::{KinematicBody, Sweep, Vec3};

/// Mechanism knobs for [`ground_trace`]; game-owned tuning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundParams {
    /// Lowest `normal · up_normal` that counts as walkable (stock 0.7).
    pub min_walk_normal: f32,
    /// How far below the body, along `-up_normal`, the probe sweeps
    /// (stock 0.25).
    pub probe_distance: f32,
    /// Moving away from the ground plane faster than this
    /// (`velocity · normal`, with `velocity · up > 0`) leaves the
    /// ground: a jump or knockback the game already applied (stock 10).
    pub lift_off_speed: f32,
}

impl GroundParams {
    /// Stock id Tech 3 values.
    pub const STOCK: Self = Self {
        min_walk_normal: 0.7,
        probe_distance: 0.25,
        lift_off_speed: 10.0,
    };
}

/// Where the body stands, from the last [`ground_trace`]. Game-owned.
/// Landing, fall damage and step sounds are the game's: compare the
/// previous state with the new one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundState {
    /// The probe hit a plane the body rests on (stock `groundPlane`),
    /// walkable or not.
    pub on_ground: bool,
    /// That plane is walkable: `plane_normal · up_normal` is at least
    /// `min_walk_normal`.
    pub walking: bool,
    pub plane_normal: Vec3,
    /// Stock number word of what the body stands on; the stock "no
    /// entity" number when airborne.
    pub entity_num: i32,
    pub surface_flags: i32,
}

impl GroundState {
    /// Not touching anything.
    pub const AIRBORNE: Self = Self {
        on_ground: false,
        walking: false,
        plane_normal: [0.0; 3],
        entity_num: EntityNum::NONE.get() as i32,
        surface_flags: 0,
    };
}

/// Probes `params.probe_distance` below `body` along `-up_normal` and
/// classifies the contact: airborne when the probe hits nothing or the
/// body is lifting off, on non-walkable ground when the plane is
/// steeper than `min_walk_normal`, walking otherwise.
///
/// A probe that starts all solid runs [`correct_all_solid`]: if it
/// finds free space, `body.origin` moves there and the probe is
/// repeated once from it; if not, the body is reported airborne and
/// stays where it is. `body` changes only when the result is `Ok`.
pub fn ground_trace<T, E>(
    body: &mut KinematicBody,
    params: &GroundParams,
    trace: &mut T,
) -> Result<GroundState, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    let _ = (body, params, trace);
    todo!("fill: probe, all-solid recovery, lift-off, walkable classification")
}

/// Looks for free space around a body that is all solid: point probes
/// of the hull at the origin offset by -1, 0 and +1 on each axis, in a
/// fixed order (x outermost, then y, then z, each -1 to +1). Returns
/// the first offset origin whose probe is not all solid, `None` if all
/// 27 are.
///
/// Recovers instead of only detecting: stock code found the free spot
/// but never moved the body there. The caller decides whether to move.
pub fn correct_all_solid<T, E>(body: &KinematicBody, trace: &mut T) -> Result<Option<Vec3>, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    let _ = (body, trace);
    todo!("fill: 27 jittered point probes in fixed order")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: correct_all_solid"]
    fn jitter_order_is_fixed() {
        // A fake trace that is all solid everywhere except origin +
        // [1, -1, 0] and origin + [1, 1, 1] returns origin + [1, -1, 0]
        // (x outermost); the probes it saw are 27 point sweeps (start ==
        // end) at most, in x, y, z order.
        todo!()
    }

    #[test]
    #[ignore = "fill: ground_trace"]
    fn lift_off_leaves_ground() {
        // Flat floor 0.1 below; velocity [0, 0, 270] (a jump the game
        // applied): ground_trace reports AIRBORNE even though the probe
        // hits, because velocity · normal exceeds lift_off_speed.
        todo!()
    }
}
