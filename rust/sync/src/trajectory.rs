//! Deterministic trajectories: where a moving thing is, and how fast it
//! moves, at any server time, from a handful of words both sides know.
//!
//! The server writes a [`Trajectory`] into its entity record (and
//! through its own codec into the wire words); the client decodes the
//! same values and evaluates them at its render time. Both sides get
//! the same bits because evaluation is pure: no clock, no global
//! gravity, no libm.
//!
//! Time is integer milliseconds. Elapsed time is
//! `at_ms.wrapping_sub(time_ms)`, converted to seconds as
//! `(elapsed as f32) * 0.001` (that exact expression, so a game that
//! evaluates the same curve elsewhere agrees). Server time wrapping
//! past `i32::MAX` therefore keeps working for trajectories that
//! started less than 2^31 ms apart.

use crate::Vec3;

/// How a trajectory moves between its start time and its stop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrajectoryKind {
    /// At `base` forever; velocity zero.
    Stationary,
    /// At `base` forever, but the client interpolates the value
    /// between snapshots instead of snapping (the timeline does this
    /// through [`crate::SnapshotWindow::interpolate`]); velocity zero.
    Interpolate,
    /// `base + delta * t` for every `t`, before the start as well
    /// (extrapolates backwards); velocity `delta`.
    Linear,
    /// Like `Linear` for `0 <= t <= duration`, then holds at
    /// `base + delta * duration`; before the start holds at `base`.
    /// Velocity is `delta` inside the window, zero outside it. A
    /// `duration_ms <= 0` never moves.
    LinearStop,
    /// `base + delta * sin(2 pi t / duration)`: oscillates around
    /// `base` with period `duration_ms`, for every `t` (no stop).
    /// Velocity is the true derivative,
    /// `delta * (2 pi / duration_s) * cos(2 pi t / duration)`. A
    /// `duration_ms <= 0` is stationary at `base`.
    Sine,
    /// `base + delta * t + accel * t^2 / 2` for every `t`, before the
    /// start as well; velocity `delta + accel * t`. `accel` is the
    /// game's, in units per second squared, along any direction: stock
    /// gravity is `[0.0, 0.0, -800.0]`, low gravity, buoyancy or a
    /// sideways current are other vectors. There is no default.
    Gravity { accel: Vec3 },
    /// Eases to a stop: `base + delta * duration_s * sin(pi/2 * f)`
    /// with `f = t / duration` clamped to `0..=1`, so it starts at
    /// speed `|delta| * pi / 2`, arrives at
    /// `base + delta * duration_s` with zero velocity, and holds there.
    /// Before the start holds at `base`. Velocity is the derivative,
    /// `delta * (pi / 2) * cos(pi/2 * f)` inside the window, zero
    /// outside it. A `duration_ms <= 0` never moves.
    NonlinearStop,
}

/// A trajectory: a kind, a start time, a duration (for the kinds that
/// stop or oscillate), a base position and a delta (velocity for the
/// linear kinds and gravity, amplitude for sine). Plain data; the game
/// owns it and codes it onto the wire itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trajectory {
    pub kind: TrajectoryKind,
    /// Server time the trajectory starts, in milliseconds.
    pub time_ms: i32,
    /// Stop or period, in milliseconds; unused by the kinds that do
    /// not stop or oscillate.
    pub duration_ms: i32,
    pub base: Vec3,
    pub delta: Vec3,
}

impl Trajectory {
    /// A trajectory at rest at `at`.
    pub const fn stationary(at: Vec3) -> Self {
        Trajectory {
            kind: TrajectoryKind::Stationary,
            time_ms: 0,
            duration_ms: 0,
            base: at,
            delta: [0.0; 3],
        }
    }

    /// Position at server time `at_ms` (stock `BG_EvaluateTrajectory`
    /// behavior, gravity parameterized; each kind's formula and its
    /// before-start and after-stop behavior is on [`TrajectoryKind`]).
    pub fn position_at(&self, at_ms: i32) -> Vec3 {
        let _ = at_ms;
        todo!("fill: per-kind position, elapsed via wrapping_sub and * 0.001")
    }

    /// Velocity, units per second, at server time `at_ms` (stock
    /// `BG_EvaluateTrajectoryDelta` behavior, with the true sine
    /// derivative; see [`TrajectoryKind::Sine`]).
    pub fn velocity_at(&self, at_ms: i32) -> Vec3 {
        let _ = at_ms;
        todo!("fill: per-kind derivative matching position_at")
    }
}

#[cfg(test)]
mod tests {
    // Each kind at its boundaries: before start (t < 0), at start
    // (t == 0), inside, exactly at stop (t == duration), after stop.
    // Position and velocity both; exact values where the formula gives
    // exact floats (choose deltas and times that are dyadic).

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn stationary_and_interpolate_hold_base_with_zero_velocity() {
        // at -1000, 0, 1000 and i32::MAX: position == base, velocity
        // == [0; 3], for both kinds.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn linear_extrapolates_both_ways() {
        // base [0,0,0], delta [100,0,0], time 1000: at 500 -> -50, at
        // 1000 -> 0, at 3000 -> 200; velocity == delta at every time.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn linear_stop_holds_before_start_and_after_stop() {
        // duration 2000: before start -> base, velocity 0; at start
        // -> base, velocity delta; at stop -> base + 2 * delta,
        // velocity delta (stop is inclusive); after stop -> base + 2 *
        // delta, velocity 0. duration 0 and negative never move.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn sine_oscillates_with_true_derivative() {
        // duration 4000: at start -> base, velocity delta * 2pi/4;
        // quarter period -> base + delta (within math::sin bound),
        // velocity ~0; half -> base; before start mirrors (odd); a
        // whole period later repeats. duration 0 -> stationary.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn gravity_uses_caller_accel_along_any_axis() {
        // accel [0,0,-800], delta [0,0,400], time 0: apex at t=500 ms
        // (velocity z == 0, position z == 100); before start
        // extrapolates the parabola; accel [0,-800,0] moves along y
        // and leaves z alone; accel [0,0,0] equals Linear bit for bit.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn nonlinear_stop_eases_to_rest() {
        // duration 1000, delta [100,0,0]: before start -> base,
        // velocity 0; at start velocity == delta * pi/2; at stop ->
        // base + delta * 1.0 and velocity ~0; after stop holds and
        // velocity is exactly 0; position is monotonic over the
        // window. duration 0 never moves.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at/velocity_at"]
    fn velocity_matches_finite_difference_of_position() {
        // For every kind with a smooth window, (p(t+1) - p(t-1)) / 0.002
        // is within tolerance of velocity_at(t) at interior times.
        todo!()
    }

    #[test]
    #[ignore = "fill: Trajectory::position_at"]
    fn elapsed_time_wraps_across_i32_max() {
        // A Linear trajectory starting at i32::MAX - 500 evaluated at
        // i32::MIN + 499 (1000 ms later, wrapped) gives base + delta.
        todo!()
    }
}
