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
    let up = body.up_normal;
    let mut origin = body.origin;
    let probe = |from: Vec3| Sweep {
        start: from,
        end: crate::math::ma(from, -params.probe_distance, up),
        mins: body.mins,
        maxs: body.maxs,
    };
    let mut hit = trace(probe(origin))?;
    if hit.all_solid {
        // Recover first, classify second: the body moves to the first
        // free jitter and the probe repeats once from there. With no
        // free jitter it stays put and reports airborne.
        let mut probe_body = *body;
        probe_body.origin = origin;
        match correct_all_solid(&probe_body, trace)? {
            Some(free) => {
                origin = free;
                hit = trace(probe(origin))?;
                if hit.all_solid {
                    body.origin = origin;
                    return Ok(GroundState::AIRBORNE);
                }
            }
            None => return Ok(GroundState::AIRBORNE),
        }
    }
    // Every trace that could fail has succeeded; only now may the
    // body change.
    body.origin = origin;
    if hit.fraction >= 1.0 {
        return Ok(GroundState::AIRBORNE);
    }
    let normal = hit.plane.normal;
    if crate::math::dot(body.velocity, up) > 0.0
        && crate::math::dot(body.velocity, normal) > params.lift_off_speed
    {
        return Ok(GroundState::AIRBORNE);
    }
    Ok(GroundState {
        on_ground: true,
        walking: crate::math::dot(normal, up) >= params.min_walk_normal,
        plane_normal: normal,
        entity_num: hit.entity_num,
        surface_flags: hit.surface_flags,
    })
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
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in -1..=1 {
                let origin = [
                    body.origin[0] + dx as f32,
                    body.origin[1] + dy as f32,
                    body.origin[2] + dz as f32,
                ];
                let hit = trace(Sweep {
                    start: origin,
                    end: origin,
                    mins: body.mins,
                    maxs: body.maxs,
                })?;
                if !hit.all_solid {
                    return Ok(Some(origin));
                }
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::Plane;
    use core::convert::Infallible;

    fn body() -> KinematicBody {
        KinematicBody {
            origin: [0.0, 0.0, 24.1],
            velocity: [0.0; 3],
            mins: [-15.0, -15.0, -24.0],
            maxs: [15.0, 15.0, 32.0],
            up_normal: [0.0, 0.0, 1.0],
        }
    }

    fn hit(fraction: f32, all_solid: bool) -> TraceResult {
        TraceResult {
            all_solid,
            start_solid: all_solid,
            fraction,
            end_pos: [0.0; 3],
            plane: Plane {
                normal: [0.0, 0.0, 1.0],
                dist: 0.0,
                kind: 2,
                signbits: 0,
            },
            surface_flags: 0,
            contents: 1,
            entity_num: 1022,
        }
    }

    #[test]
    fn jitter_order_is_fixed() {
        let origin = [100.0, 200.0, 300.0];
        let mut b = body();
        b.origin = origin;
        let mut probes = [[0.0; 3]; 27];
        let mut probe_count = 0;
        let free = correct_all_solid(&b, &mut |sweep: Sweep| -> Result<TraceResult, Infallible> {
            assert_eq!(sweep.start, sweep.end, "point probes only");
            probes[probe_count] = sweep.start;
            probe_count += 1;
            let free_here =
                sweep.start == [101.0, 199.0, 300.0] || sweep.start == [101.0, 201.0, 301.0];
            Ok(hit(0.0, !free_here))
        })
        .unwrap();
        assert_eq!(free, Some([101.0, 199.0, 300.0]));
        assert!(probe_count <= 27);
        // x outermost, then y, then z, each -1 to +1.
        assert_eq!(probes[0], [99.0, 199.0, 299.0]);
        assert_eq!(probes[1], [99.0, 199.0, 300.0]);
        assert_eq!(probes[3], [99.0, 200.0, 299.0]);
        assert_eq!(probes[9], [100.0, 199.0, 299.0]);
    }

    #[test]
    fn lift_off_leaves_ground() {
        let mut b = body();
        b.velocity = [0.0, 0.0, 270.0];
        let ground = ground_trace(&mut b, &GroundParams::STOCK, &mut |_sweep: Sweep| {
            Ok::<TraceResult, Infallible>(hit(0.4, false))
        })
        .unwrap();
        assert_eq!(ground, GroundState::AIRBORNE);
        // Slow rise under the lift-off speed still counts as ground.
        b.velocity = [0.0, 0.0, 5.0];
        let ground = ground_trace(&mut b, &GroundParams::STOCK, &mut |_sweep: Sweep| {
            Ok::<TraceResult, Infallible>(hit(0.4, false))
        })
        .unwrap();
        assert!(ground.on_ground && ground.walking);
        assert_eq!(ground.entity_num, 1022);
    }
}
