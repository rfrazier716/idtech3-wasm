//! Slide movement: sweep the hull along its velocity, clip against
//! what it hits, and slide along creases; and the step-up variant that
//! climbs ledges along the body's up direction.

use contracts::{HitEntity, TraceResult};

use crate::math::{add, cross, dot, length, ma, normalize, reject, scale};
use crate::{GroundState, KinematicBody, Sweep, Vec3, clip_velocity};

/// Sweeps per [`slide_move`] call (stock four bumps).
pub const SLIDE_BUMPS: usize = 4;

/// Planes the crease solver keeps per call: the ground plane, the
/// starting velocity direction, and one per bump (stock five).
pub const SLIDE_PLANES: usize = 5;

/// Distinct touched entity numbers a report holds. Bound, not a guess:
/// [`step_slide_move`] makes at most two slides of [`SLIDE_BUMPS`]
/// sweeps plus its up and down sweeps, ten hits in all, so a report
/// never drops one.
pub const TOUCH_CAPACITY: usize = 16;

const _: () = assert!(TOUCH_CAPACITY >= 10);

/// Mechanism knobs for [`slide_move`]; game-owned tuning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideParams {
    /// Pushes clipped velocity off each plane (stock 1.001); see
    /// [`crate::clip_velocity`].
    pub overclip: f32,
}

impl SlideParams {
    /// Stock id Tech 3 values.
    pub const STOCK: Self = Self { overclip: 1.001 };
}

/// Mechanism knobs for [`step_slide_move`]; game-owned tuning. Stance
/// hull sizes are not here: the step uses the body's own hull.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepParams {
    pub slide: SlideParams,
    /// Highest ledge climbed, along `up_normal` (stock 18).
    pub step_height: f32,
    /// Lowest `normal · up_normal` that counts as floor (stock 0.7).
    pub min_walk_normal: f32,
    /// Lookahead guard: before stepping, sweep down from the start by
    /// `step_height`; if the plain slide left the body moving up
    /// (`velocity · up > 0`, checked after that slide, as stock does)
    /// and that sweep finds no walkable floor, keep the plain slide and
    /// do not step. Stops a jump from being turned into a step over a
    /// ledge. Stock behavior; on in [`StepParams::STOCK`].
    pub lookahead: bool,
    /// Phantom-lift guard: on top of the farther-progress
    /// selection, keep the stepped result only if its final down sweep
    /// lands on walkable floor; otherwise keep the plain slide. Stops
    /// degenerate stairs (a ledge edge, a sliver, a ceiling just above)
    /// from lifting the body without a landing. Not stock; off in
    /// [`StepParams::STOCK`].
    pub phantom_lift: bool,
}

impl StepParams {
    /// Stock id Tech 3 values and guards.
    pub const STOCK: Self = Self {
        slide: SlideParams::STOCK,
        step_height: 18.0,
        min_walk_normal: 0.7,
        lookahead: true,
        phantom_lift: false,
    };
}

/// What a slide or step did. The game decides what any of it means:
/// impact damage, step events and touch callbacks are its policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideReport {
    /// A sweep hit something and velocity was clipped (stock
    /// `PM_SlideMove`'s return).
    pub clipped: bool,
    /// The sweep started all solid: velocity along up was zeroed and
    /// the body did not move.
    pub stuck: bool,
    /// Largest speed lost into any one plane this call, units per
    /// second (`-(velocity · normal)` before clipping, at most one
    /// value per hit). Input for a game's impact rules.
    pub impact_speed: f32,
    /// Distance stepped along `up_normal`; zero for a plain slide.
    pub step_delta: f32,
    touched: [HitEntity; TOUCH_CAPACITY],
    touched_count: usize,
}

impl SlideReport {
    /// Nothing hit, nothing touched.
    pub const EMPTY: Self = Self {
        clipped: false,
        stuck: false,
        impact_speed: 0.0,
        step_delta: 0.0,
        touched: [HitEntity::None; TOUCH_CAPACITY],
        touched_count: 0,
    };

    /// Distinct things the sweeps hit, in first-hit order, the world
    /// included. Reported only; nothing in this crate acts on them.
    pub fn touched(&self) -> &[HitEntity] {
        &self.touched[..self.touched_count]
    }

    /// Records a hit's entity, skipping duplicates and
    /// [`HitEntity::None`].
    pub(crate) fn touch(&mut self, entity: HitEntity) {
        if entity == HitEntity::None {
            return;
        }
        if self.touched().contains(&entity) {
            return;
        }
        if self.touched_count < TOUCH_CAPACITY {
            self.touched[self.touched_count] = entity;
            self.touched_count += 1;
        }
    }

    /// Folds a later report into this one (step = two slides).
    pub(crate) fn merge(&mut self, other: &SlideReport) {
        self.clipped |= other.clipped;
        self.stuck |= other.stuck;
        if other.impact_speed > self.impact_speed {
            self.impact_speed = other.impact_speed;
        }
        if other.step_delta > self.step_delta {
            self.step_delta = other.step_delta;
        }
        for &entity in other.touched() {
            self.touch(entity);
        }
    }
}

/// Sweeps `body` along its velocity for `dt` seconds, clipping against
/// up to [`SLIDE_PLANES`] planes over [`SLIDE_BUMPS`] sweeps.
///
/// With nonzero `gravity` (units/s², any direction), velocity is
/// integrated over the step with the start and end average, and on
/// ground the velocity is clipped to the ground plane first. Against
/// one plane velocity is clipped; against two it slides along their
/// crease (the cross product); against three it stops. Velocity
/// reversed against the starting direction stops the body rather than
/// tunneling back through. On a full sweep the end velocity includes
/// gravity's whole step.
///
/// `body` changes only when the result is `Ok`.
pub fn slide_move<T, E>(
    body: &mut KinematicBody,
    ground: &GroundState,
    gravity: Vec3,
    dt: f32,
    params: &SlideParams,
    trace: &mut T,
) -> Result<SlideReport, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    if dt <= 0.0 {
        return Ok(SlideReport::EMPTY);
    }
    let overclip = params.overclip;
    let has_gravity = dot(gravity, gravity) != 0.0;
    // The end velocity carries gravity's whole step; the move velocity
    // is the start/end average, so displacement integrates gravity
    // over the step. On ground both are clipped to the ground plane
    // before sweeping. A completed sweep ends at the end velocity
    // (clipped against every plane hit); a stopped one ends at the
    // clipped move velocity.
    let mut end_velocity = if has_gravity {
        ma(body.velocity, dt, gravity)
    } else {
        body.velocity
    };
    if has_gravity && ground.on_ground {
        end_velocity = clip_velocity(end_velocity, ground.plane_normal, overclip);
    }
    let mut velocity = if has_gravity {
        scale(add(body.velocity, end_velocity), 0.5)
    } else {
        body.velocity
    };
    if has_gravity && ground.on_ground {
        velocity = clip_velocity(velocity, ground.plane_normal, overclip);
    }
    let primal = velocity;
    let mut origin = body.origin;
    let mut report = SlideReport::EMPTY;

    // Planes velocity must not move into: the ground, the starting
    // direction (so a clip cannot reverse the body back through
    // where it came from), then one per bump.
    let mut planes = [[0.0; 3]; SLIDE_PLANES];
    let mut num_planes = 0usize;
    if ground.on_ground {
        planes[num_planes] = ground.plane_normal;
        num_planes += 1;
    }
    if length(velocity) > 0.0 {
        planes[num_planes] = normalize(velocity).0;
        num_planes += 1;
    }

    let mut time_left = dt;
    let mut completed = false;
    let mut stopped = false;
    for _bump in 0..SLIDE_BUMPS {
        if time_left <= 0.0 {
            completed = true;
            break;
        }
        let end = ma(origin, time_left, velocity);
        let hit = trace(Sweep {
            start: origin,
            end,
            mins: body.mins,
            maxs: body.maxs,
        })?;
        if hit.all_solid {
            report.clipped = true;
            report.stuck = true;
            report.touch(hit.entity);
            velocity = reject(velocity, body.up_normal);
            end_velocity = velocity;
            break;
        }
        if hit.fraction > 0.0 {
            origin = hit.end_pos;
        }
        if hit.fraction >= 1.0 {
            completed = true;
            break;
        }
        report.clipped = true;
        report.touch(hit.entity);
        let impact = -dot(velocity, hit.plane.normal);
        if impact > report.impact_speed {
            report.impact_speed = impact;
        }
        time_left -= time_left * hit.fraction;
        end_velocity = clip_velocity(end_velocity, hit.plane.normal, overclip);
        if num_planes >= SLIDE_PLANES {
            velocity = [0.0; 3];
            end_velocity = velocity;
            break;
        }
        if !(0..num_planes).any(|i| dot(planes[i], hit.plane.normal) > 0.999) {
            planes[num_planes] = hit.plane.normal;
            num_planes += 1;
        }
        // Project velocity out of every plane it moves into. Against
        // two planes it slides along their crease; a crease that
        // still moves into a third plane stops the body. Tangent
        // (dot near zero) is allowed: walking along a wall on the
        // ground is tangent to both.
        const INTO_EPS: f32 = 1e-4;
        let mut i = 0;
        while i < num_planes && !stopped {
            if dot(velocity, planes[i]) >= -INTO_EPS {
                i += 1;
                continue;
            }
            let mut clipvel = clip_velocity(velocity, planes[i], overclip);
            let mut j = 0;
            while j < num_planes {
                if j == i || dot(clipvel, planes[j]) >= -INTO_EPS {
                    j += 1;
                    continue;
                }
                let (dir, dir_len) = normalize(cross(planes[i], planes[j]));
                if dir_len == 0.0 {
                    // Parallel planes: clip against the second and
                    // keep checking the rest.
                    clipvel = clip_velocity(clipvel, planes[j], overclip);
                    j += 1;
                    continue;
                }
                clipvel = scale(dir, dot(dir, velocity));
                let mut k = 0;
                while k < num_planes {
                    if k != i && k != j && dot(clipvel, planes[k]) < -INTO_EPS {
                        velocity = [0.0; 3];
                        end_velocity = velocity;
                        stopped = true;
                        break;
                    }
                    k += 1;
                }
                if stopped {
                    break;
                }
                j += 1;
            }
            if !stopped {
                velocity = clipvel;
            }
            break;
        }
        if stopped {
            break;
        }
        if dot(primal, primal) > 0.0 && dot(velocity, primal) <= 0.0 {
            velocity = [0.0; 3];
            end_velocity = velocity;
            break;
        }
    }
    if completed {
        velocity = end_velocity;
    }
    body.origin = origin;
    body.velocity = velocity;
    Ok(report)
}

/// [`slide_move`], and if that was blocked, the step: sweep up by
/// `step_height` along `body.up_normal`, slide from there, sweep back
/// down by the height actually climbed, and clip velocity to the
/// floor landed on. Selection is the Quake 2 rule, not stock id
/// Tech 3 (stock `PM_StepSlideMove` always keeps the stepped
/// result): here the stepped result is kept only when it got farther
/// than the plain slide perpendicular to up, so a ledge above
/// `step_height` refuses the step instead of lifting the body
/// against it; the guards in `params` can only refuse it further.
/// `step_delta` reports the height gained.
///
/// Works for any unit `up_normal`, so a wall-walking body steps along
/// its own up. `body` changes only when the result is `Ok`.
pub fn step_slide_move<T, E>(
    body: &mut KinematicBody,
    ground: &GroundState,
    gravity: Vec3,
    dt: f32,
    params: &StepParams,
    trace: &mut T,
) -> Result<SlideReport, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    let start_origin = body.origin;
    let start_velocity = body.velocity;
    let up = body.up_normal;

    let mut plain_body = *body;
    let plain_report = slide_move(&mut plain_body, ground, gravity, dt, &params.slide, trace)?;
    if !plain_report.clipped || params.step_height <= 0.0 {
        *body = plain_body;
        return Ok(plain_report);
    }

    if params.lookahead && dot(plain_body.velocity, up) > 0.0 {
        // Rising with no walkable floor under the start: this is a
        // jump, not a step. Keep the plain slide.
        let down = trace(Sweep {
            start: start_origin,
            end: ma(start_origin, -params.step_height, up),
            mins: body.mins,
            maxs: body.maxs,
        })?;
        if down.fraction >= 1.0 || dot(down.plane.normal, up) < params.min_walk_normal {
            *body = plain_body;
            return Ok(plain_report);
        }
    }

    // The stepped attempt, from the start state: sweep up, slide,
    // sweep back down, clip velocity to the floor landed on.
    let mut stepped_body = *body;
    let mut report = plain_report;
    let up_hit = trace(Sweep {
        start: start_origin,
        end: ma(start_origin, params.step_height, up),
        mins: body.mins,
        maxs: body.maxs,
    })?;
    if up_hit.all_solid {
        *body = plain_body;
        return Ok(plain_report);
    }
    if up_hit.fraction < 1.0 {
        report.touch(up_hit.entity);
    }
    let climbed = dot(crate::math::sub(up_hit.end_pos, start_origin), up).max(0.0);
    stepped_body.origin = up_hit.end_pos;
    stepped_body.velocity = start_velocity;
    let slide_report = slide_move(&mut stepped_body, ground, gravity, dt, &params.slide, trace)?;
    report.merge(&slide_report);

    let down_hit = trace(Sweep {
        start: stepped_body.origin,
        end: ma(stepped_body.origin, -climbed, up),
        mins: body.mins,
        maxs: body.maxs,
    })?;
    let landed_walkable = down_hit.fraction < 1.0
        && !down_hit.all_solid
        && dot(down_hit.plane.normal, up) >= params.min_walk_normal;
    if !down_hit.all_solid && down_hit.fraction < 1.0 {
        stepped_body.origin = down_hit.end_pos;
        stepped_body.velocity = clip_velocity(
            stepped_body.velocity,
            down_hit.plane.normal,
            params.slide.overclip,
        );
        report.touch(down_hit.entity);
        report.clipped = true;
    }

    // Quake 2 selection (not stock id Tech 3): keep the stepped
    // result only if it got farther
    // perpendicular to up than the plain slide. The phantom-lift guard
    // additionally requires a walkable landing.
    let plain_progress = length(reject(
        crate::math::sub(plain_body.origin, start_origin),
        up,
    ));
    let stepped_progress = length(reject(
        crate::math::sub(stepped_body.origin, start_origin),
        up,
    ));
    if stepped_progress <= plain_progress || (params.phantom_lift && !landed_walkable) {
        *body = plain_body;
        return Ok(plain_report);
    }

    let step_delta = dot(crate::math::sub(stepped_body.origin, start_origin), up);
    report.step_delta = if step_delta > 0.0 { step_delta } else { 0.0 };
    *body = stepped_body;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_touch_dedupes_and_skips_none() {
        let mut report = SlideReport::EMPTY;
        report.touch(HitEntity::Entity(5));
        report.touch(HitEntity::World);
        report.touch(HitEntity::Entity(5));
        report.touch(HitEntity::None);
        assert_eq!(report.touched(), &[HitEntity::Entity(5), HitEntity::World]);
        let mut other = SlideReport::EMPTY;
        other.touch(HitEntity::Entity(5));
        other.touch(HitEntity::Entity(7));
        other.clipped = true;
        other.impact_speed = 42.0;
        report.merge(&other);
        assert_eq!(
            report.touched(),
            &[HitEntity::Entity(5), HitEntity::World, HitEntity::Entity(7)]
        );
        assert!(report.clipped);
        assert_eq!(report.impact_speed, 42.0);
    }

    #[test]
    fn report_capacity_covers_worst_case_step() {
        // Two slides of four bumps plus the up and down sweeps make at
        // most ten hits; all ten distinct numbers must be reported.
        let mut report = SlideReport::EMPTY;
        for entity in 0..10 {
            report.touch(HitEntity::Entity(entity));
        }
        assert_eq!(report.touched().len(), 10);
    }
}
