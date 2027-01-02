//! The body of [`contracts::ClientCollision`]: one query against one
//! shape of the client's map. The QVM adapter's `CG_CM_*` traps and
//! native games both arrive here; each shape is swept the way the
//! server sweeps it (`server::Scene`).

use alloc::string::String;

use collision::{Bounds, Pose, Rules, Scratch, Space, Sweep, Trace, Vec3 as ClipVec3};
use contracts::{ClipTrace, Collider, GameFault, HitEntity, Plane, TraceResult, Vec3};

/// What the host lends a query: its loaded map, the sweep buffers
/// and the platform trigonometry the server turns brush models with.
pub struct ClipWorld<'a> {
    pub space: &'a mut Space,
    pub scratch: &'a mut Scratch,
    pub trig: fn(f64) -> (f64, f64),
}

/// A collider as the collision world takes it: a clip handle and,
/// for everything but the static world, where it stands.
fn place(world: &mut ClipWorld<'_>, collider: &Collider) -> Result<(i32, Option<Pose>), GameFault> {
    Ok(match *collider {
        Collider::World => (0, None),
        Collider::InlineModel {
            index,
            origin,
            angles,
        } => {
            let handle = i32::try_from(index)
                .ok()
                .and_then(|index| world.space.submodel_handle(index).ok())
                .ok_or_else(|| GameFault::Drop(String::from("CM_InlineModel: bad number")))?;
            let axes = collision::entity_axes(angles, &world.trig);
            let origin = ClipVec3(origin);
            (handle, Some(Pose { origin, axes }))
        }
        Collider::Box { mins, maxs, origin } => {
            let bounds = Bounds {
                mins: ClipVec3(mins),
                maxs: ClipVec3(maxs),
            };
            let handle = world.space.set_temp_box(bounds, false).handle();
            let origin = ClipVec3(origin);
            (handle, Some(Pose { origin, axes: None }))
        }
    })
}

pub(super) fn trace(
    world: Option<ClipWorld<'_>>,
    request: &ClipTrace,
    collider: &Collider,
) -> Result<TraceResult, GameFault> {
    let miss = Trace {
        fraction: 1.0,
        end_pos: ClipVec3(request.end),
        ..Trace::default()
    };
    let Some(mut world) = world.filter(|world| world.space.is_loaded()) else {
        return Ok(result(miss, HitEntity::None));
    };
    let (handle, pose) = place(&mut world, collider)?;
    let sweep = Sweep {
        start: ClipVec3(request.start),
        end: ClipVec3(request.end),
        bounds: Bounds {
            mins: ClipVec3(request.mins),
            maxs: ClipVec3(request.maxs),
        },
        mask: request.content_mask,
        capsule: request.capsule,
    };
    let rules = Rules::default();
    let outcome = match pose {
        None => world.space.sweep(handle, sweep, rules, world.scratch),
        Some(pose) => world
            .space
            .sweep_transformed(handle, sweep, pose, rules, world.scratch),
    }
    // `place` checked the handle.
    .map_err(|_| GameFault::Drop(String::from("CM_BoxTrace: bad handle")))?;
    world.space.record_outcome(&outcome);
    let hit_world = pose.is_none() && outcome.trace.fraction != 1.0;
    let entity = if hit_world {
        HitEntity::World
    } else {
        HitEntity::None
    };
    Ok(result(outcome.trace, entity))
}

pub(super) fn point_contents(
    world: Option<ClipWorld<'_>>,
    point: Vec3,
    collider: &Collider,
) -> Result<i32, GameFault> {
    let Some(mut world) = world.filter(|world| world.space.is_loaded()) else {
        return Ok(0);
    };
    let (handle, pose) = place(&mut world, collider)?;
    let point = ClipVec3(point);
    match pose {
        None => world.space.contents_at(point, handle),
        Some(pose) => world.space.contents_at_pose(point, handle, pose),
    }
    .map(|(contents, _)| contents)
    .map_err(|_| GameFault::Drop(String::from("CM_PointContents: bad handle")))
}

pub(super) fn inline_model_count(world: Option<ClipWorld<'_>>) -> u32 {
    world.map_or(0, |world| world.space.submodel_count() as u32)
}

fn result(trace: Trace, entity: HitEntity) -> TraceResult {
    TraceResult {
        all_solid: trace.all_solid,
        start_solid: trace.start_solid,
        fraction: trace.fraction,
        end_pos: trace.end_pos.0,
        plane: Plane {
            normal: trace.plane.normal.0,
            dist: trace.plane.dist,
            kind: trace.plane.plane_type,
            signbits: trace.plane.sign_mask,
        },
        surface_flags: trace.surface_flags,
        contents: trace.contents,
        entity,
    }
}
