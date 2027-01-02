//! The cgame's `CG_CM_*` traps over [`ClientCollision`]: clip
//! handles, guest vectors and the guest `trace_t` are QVM shapes,
//! so they stay here; the query is the capability's.

use alloc::format;

use contracts::{ClipTrace, Collider, HitEntity, SessionCtx, TraceResult, Vec3};
use engine::client::ClientState;
use engine::guest::{GuestAccess, Trap};
use engine::output::Fault;

use super::guestio;

/// Stock `BOX_MODEL_HANDLE`.
const BOX: i32 = 255;
/// Stock `CAPSULE_MODEL_HANDLE`. It names no shape of its own: like
/// any handle it resolves only on a map with that many inline models.
const CAPSULE: i32 = 254;

/// `CG_CM_*` traps 19, 20, 22-26 and 82-84.
pub(super) fn trap(
    state: &mut ClientState,
    trap: &Trap,
    guest: &mut dyn GuestAccess,
) -> Result<i32, Fault> {
    match trap.number {
        19 => Ok(SessionCtx::new(state).collision().inline_model_count() as i32),
        20 => {
            let index = trap.arg(1);
            if index < 0 || index as u32 >= SessionCtx::new(state).collision().inline_model_count()
            {
                return Err(Fault::Drop(format!("CM_InlineModel: bad index {index}")));
            }
            Ok(index)
        }
        22 | 82 => {
            state.clip_box = (vec3(guest, trap.arg(1)), vec3(guest, trap.arg(2)));
            Ok(if trap.number == 82 { CAPSULE } else { BOX })
        }
        23 | 24 => {
            let point = vec3(guest, trap.arg(1));
            let (origin, angles, name) = if trap.number == 24 {
                (
                    vec3(guest, trap.arg(3)),
                    vec3(guest, trap.arg(4)),
                    "CM_TransformedPointContents",
                )
            } else {
                ([0.0; 3], [0.0; 3], "CM_PointContents")
            };
            let transformed = trap.number == 24;
            let handle = trap.arg(2);
            let Some(collider) = collider(state, handle, transformed, origin, angles, name)? else {
                return Ok(0);
            };
            SessionCtx::new(state)
                .collision()
                .point_contents(point, &collider)
                .map_err(guestio::fault)
        }
        _ => {
            let transformed = matches!(trap.number, 26 | 84);
            let request = ClipTrace {
                start: vec3(guest, trap.arg(2)),
                end: vec3(guest, trap.arg(3)),
                mins: vec3(guest, trap.arg(4)),
                maxs: vec3(guest, trap.arg(5)),
                content_mask: trap.arg(7),
                capsule: matches!(trap.number, 83 | 84),
            };
            let (origin, angles, name) = if transformed {
                (
                    vec3(guest, trap.arg(8)),
                    vec3(guest, trap.arg(9)),
                    "CM_TransformedBoxTrace",
                )
            } else {
                ([0.0; 3], [0.0; 3], "CM_BoxTrace")
            };
            let handle = trap.arg(6);
            let collider = collider(state, handle, transformed, origin, angles, name)?;
            let mut trace = match collider {
                Some(collider) => SessionCtx::new(state)
                    .collision()
                    .trace(&request, &collider)
                    .map_err(guestio::fault)?,
                None => clear_miss(request.end),
            };
            // `CM_BoxTrace` ends a clear move exactly at `end`; only
            // the transformed call interpolates it.
            if !transformed && trace.fraction == 1.0 {
                trace.end_pos = request.end;
            }
            write_trace(guest, trap.arg(1) as u32, &trace);
            Ok(0)
        }
    }
}

/// What a clip handle names, or `None` with no map (every handle
/// then answers as empty space).
fn collider(
    state: &mut ClientState,
    handle: i32,
    transformed: bool,
    origin: Vec3,
    angles: Vec3,
    name: &str,
) -> Result<Option<Collider>, Fault> {
    let count = SessionCtx::new(state).collision().inline_model_count();
    if count == 0 {
        return Ok(None);
    }
    let bad = || Fault::Drop(format!("{name}: bad handle {handle}"));
    let index = u32::try_from(handle).map_err(|_| bad())?;
    Ok(Some(if handle == 0 && !transformed {
        Collider::World
    } else if index < count {
        Collider::InlineModel {
            index,
            origin,
            angles,
        }
    } else if handle == BOX {
        let (mins, maxs) = state.clip_box;
        Collider::Box { mins, maxs, origin }
    } else {
        return Err(bad());
    }))
}

/// A null guest pointer reads as the zero vector.
fn vec3(guest: &dyn GuestAccess, address: i32) -> Vec3 {
    if address == 0 {
        return [0.0; 3];
    }
    guest.vec3(address as u32)
}

fn clear_miss(end: Vec3) -> TraceResult {
    TraceResult {
        all_solid: false,
        start_solid: false,
        fraction: 1.0,
        end_pos: end,
        plane: Default::default(),
        surface_flags: 0,
        contents: 0,
        entity: HitEntity::None,
    }
}

/// The guest `trace_t`. `CM_*` leaves `entityNum` zero; the cgame
/// fills it in (`CG_Trace`).
fn write_trace(guest: &mut dyn GuestAccess, at: u32, trace: &TraceResult) {
    guest.set_word(at, i32::from(trace.all_solid));
    guest.set_word(at + 4, i32::from(trace.start_solid));
    guest.set_float(at + 8, trace.fraction);
    for i in 0..3 {
        guest.set_float(at + 12 + 4 * i, trace.end_pos[i as usize]);
        guest.set_float(at + 24 + 4 * i, trace.plane.normal[i as usize]);
    }
    guest.set_float(at + 36, trace.plane.dist);
    guest.set_byte(at + 40, trace.plane.kind);
    guest.set_byte(at + 41, trace.plane.signbits);
    guest.set_byte(at + 42, 0);
    guest.set_byte(at + 43, 0);
    guest.set_word(at + 44, trace.surface_flags);
    guest.set_word(at + 48, trace.contents);
    guest.set_word(at + 52, 0);
}
