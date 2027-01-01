//! Bouncing fragments over a caller trace.
//!
//! C is the spec: `CG_AddFragment` and `CG_ReflectVelocity`
//! (`engine/code/cgame/cg_localents.c`). A fragment follows its
//! trajectory; each frame stock traces a point from where the fragment
//! was last drawn to where the trajectory now puts it. A clear trace
//! moves it. A hit reflects the velocity evaluated at the hit time
//! `cg.time - cg.frametime + cg.frametime * fraction` about the hit
//! plane, scales it by the bounce factor, restarts the trajectory at
//! the hit point at the current time, and stops it (stationary) when
//! the trace was all solid or the plane faces up and the vertical speed
//! is under 40 or under `-frametime * vz`.
//!
//! Not carried over: `localEntity_t` and its `refEntity`, `CG_Trace`
//! with its hard-coded point hull and `CONTENTS_SOLID`, the blood trail,
//! bounce marks and sounds, the `CONTENTS_NODROP` free, tumbling, and
//! the sink-into-the-ground before removal. Those are game policy: the
//! caller's trace closure picks hull, pass entity and content mask, and
//! [`FragmentOutcome::Bounced`] hands back the whole trace so the game
//! decides marks, sounds and removal.
//!
//! Kept: the hit-time expression and its truncation to integer
//! milliseconds (in f32, as QVM code ran it, so precision falls off
//! past 2^24 ms of server time as stock does); reflect then scale; the
//! trajectory keeping its kind and restarting from the hit point at
//! the frame time with the reflected velocity (a stop makes it
//! `Stationary` at the hit point); the stop rule, with
//! "up" and the 40 ups threshold as [`BounceParams`] (stock is
//! `[0, 0, 1]` and `40.0`); and the drawn origin *not* moving on the
//! bounce frame or while resting: stock draws `refEntity.origin`,
//! which only free flight updates, so a fragment rests where it was
//! last drawn, a little above the surface.
//!
//! Time model: integer milliseconds. Positions come from the
//! trajectory's closed form at `now_ms`, not from integrating `dt`, so
//! free flight is frame-rate independent; `frame_ms` only enters the
//! hit time and the stop rule, as in stock.

use contracts::{TraceResult, Vec3};
use sync::{Trajectory, TrajectoryKind};

/// A fragment's motion: its trajectory (the game builds it with its own
/// gravity) and how much speed survives a bounce. Game-owned, usually a
/// field of the game's effect type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FragmentMotion {
    pub pos: Trajectory,
    /// Stock `bounceFactor`: reflected velocity is scaled by this.
    pub bounce_factor: f32,
}

impl FragmentMotion {
    /// Resting: the trajectory is stationary and no trace is made.
    pub fn resting(&self) -> bool {
        self.pos.kind == TrajectoryKind::Stationary
    }
}

/// The game's bounce rules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BounceParams {
    /// Which way is up for the stop rule; unit length.
    pub up: Vec3,
    /// Upward speed (units per second) under which a bounce off an
    /// up-facing plane stops the fragment.
    pub rest_speed: f32,
}

impl BounceParams {
    /// Stock: `[0, 0, 1]`, 40 units per second.
    pub const STOCK: Self = Self {
        up: [0.0, 0.0, 1.0],
        rest_speed: 40.0,
    };
}

/// What one step did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FragmentOutcome {
    /// Resting: nothing traced; keep drawing at the last drawn origin.
    Resting,
    /// Free flight: draw at `origin` (it becomes the next drawn origin).
    Moved { origin: Vec3 },
    /// Hit something: the trajectory was reflected and restarted at
    /// `trace.end_pos`; keep drawing at the last drawn origin this
    /// frame (stock). `stopped` says the fragment is now resting.
    /// The game decides marks, sounds, and removal (no-drop) from
    /// `trace`; removing it is simply dropping the effect.
    Bounced { trace: TraceResult, stopped: bool },
}

/// Stock `CG_ReflectVelocity`'s vector math: `velocity` reflected about
/// the plane `normal` (`v - 2 (v . n) n`), then scaled by
/// `bounce_factor`, in stock operation order.
pub fn reflect_velocity(velocity: Vec3, normal: Vec3, bounce_factor: f32) -> Vec3 {
    let dot = deterministic_math::dot(velocity, normal);
    let reflected = deterministic_math::ma(velocity, -2.0 * dot, normal);
    deterministic_math::scale(reflected, bounce_factor)
}

/// Advances `frag` to `now_ms`, `frame_ms` after the previous frame.
///
/// `drawn` is where the game last drew the fragment. When not resting,
/// traces from `drawn` to the trajectory position at `now_ms` with
/// `trace(start, end)`; a `fraction` of exactly 1.0 is free flight,
/// anything else bounces (module docs). `frag` changes only on `Ok`.
pub fn step_fragment<T, E>(
    frag: &mut FragmentMotion,
    drawn: Vec3,
    now_ms: i32,
    frame_ms: i32,
    params: &BounceParams,
    trace: &mut T,
) -> Result<FragmentOutcome, E>
where
    T: FnMut(Vec3, Vec3) -> Result<TraceResult, E>,
{
    if frag.resting() {
        return Ok(FragmentOutcome::Resting);
    }
    let target = frag.pos.position_at(now_ms);
    let result = trace(drawn, target)?;
    if result.fraction == 1.0 {
        return Ok(FragmentOutcome::Moved { origin: target });
    }
    // Stock hit time, in f32 with truncation, precision loss past
    // 2^24 ms kept: cg.time - cg.frametime + cg.frametime * fraction.
    let hit_time =
        (now_ms.wrapping_sub(frame_ms) as f32 + frame_ms as f32 * result.fraction) as i32;
    let velocity = frag.pos.velocity_at(hit_time);
    let reflected = reflect_velocity(velocity, result.plane.normal, frag.bounce_factor);
    // Stock stop rule, with up and the threshold parameterized:
    // allsolid, or an up-facing plane and the upward speed under the
    // threshold or under -frametime * vz.
    let up_speed = deterministic_math::dot(reflected, params.up);
    let stopped = result.all_solid
        || (deterministic_math::dot(result.plane.normal, params.up) > 0.0
            && (up_speed < params.rest_speed || up_speed < -(frame_ms as f32) * up_speed));
    frag.pos.base = result.end_pos;
    frag.pos.time_ms = now_ms;
    frag.pos.delta = reflected;
    if stopped {
        frag.pos.kind = TrajectoryKind::Stationary;
    }
    Ok(FragmentOutcome::Bounced {
        trace: result,
        stopped,
    })
}
