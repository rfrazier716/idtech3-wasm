//! Slide movement: sweep the hull along its velocity, clip against
//! what it hits, and slide along creases; and the step-up variant that
//! climbs ledges along the body's up direction.

use contracts::TraceResult;

use crate::{GroundState, KinematicBody, Sweep, Vec3};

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
    /// `step_height`; if the body is moving up (`velocity · up > 0`)
    /// and that sweep finds no walkable floor, keep the plain slide and
    /// do not step. Stops a jump from being turned into a step over a
    /// ledge. Stock behavior; on in [`StepParams::STOCK`].
    pub lookahead: bool,
    /// Phantom-lift guard: keep the stepped result only if its final
    /// down sweep lands on walkable floor and it got farther than the
    /// plain slide perpendicular to up; otherwise keep the plain slide.
    /// Stops degenerate stairs (a ledge edge, a sliver, a ceiling just
    /// above) from lifting the body without progress. Not stock; off in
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
    touched: [i32; TOUCH_CAPACITY],
    touched_count: usize,
}

impl SlideReport {
    /// Nothing hit, nothing touched.
    pub const EMPTY: Self = Self {
        clipped: false,
        stuck: false,
        impact_speed: 0.0,
        step_delta: 0.0,
        touched: [0; TOUCH_CAPACITY],
        touched_count: 0,
    };

    /// Distinct entity numbers (the trace's stock number word) the
    /// sweeps hit, in first-hit order, the world's number included.
    /// Reported only; nothing in this crate acts on them.
    pub fn touched(&self) -> &[i32] {
        &self.touched[..self.touched_count]
    }

    /// Records a hit's entity, skipping duplicates and the stock "no
    /// entity" number.
    pub(crate) fn touch(&mut self, entity_num: i32) {
        let _ = entity_num;
        todo!("fill: dedupe into touched, skip EntityNum::NONE")
    }

    /// Folds a later report into this one (step = two slides).
    pub(crate) fn merge(&mut self, other: &SlideReport) {
        let _ = other;
        todo!("fill: or flags, max impact, union touched in order")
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
    let _ = (body, ground, gravity, dt, params, trace);
    todo!("fill: bump loop, plane list, crease solver, gravity average")
}

/// [`slide_move`], and if that was blocked, the step: sweep up by
/// `step_height` along `body.up_normal`, slide from there, sweep back
/// down, and clip velocity to the floor landed on. Keeps whichever of
/// the plain and stepped results the guards in `params` allow
/// (stock: the stepped one). `step_delta` reports the height gained.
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
    let _ = (body, ground, gravity, dt, params, trace);
    todo!("fill: plain slide, lookahead, up/slide/down, phantom-lift guard")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: report"]
    fn report_touch_dedupes_and_skips_none() {
        // touch(5), touch(1022), touch(5), touch(1023): touched() is
        // [5, 1022]; merge of [5, 7] into [5, 1022] gives [5, 1022, 7].
        todo!()
    }

    #[test]
    #[ignore = "fill: report"]
    fn report_capacity_covers_worst_case_step() {
        // Ten distinct entity numbers (two slides of four bumps plus the
        // up and down sweeps) all appear in touched(); TOUCH_CAPACITY is
        // at least that.
        todo!()
    }
}
