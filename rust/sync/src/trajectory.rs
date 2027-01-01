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
use crate::math::{ma, scale};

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
    /// Elapsed time is reduced modulo the period in integer
    /// milliseconds before the phase is formed, so the phase stays
    /// within one turn however long the server has been running.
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
        let elapsed_ms = at_ms.wrapping_sub(self.time_ms);
        let t = (elapsed_ms as f32) * 0.001;
        match self.kind {
            TrajectoryKind::Stationary | TrajectoryKind::Interpolate => self.base,
            TrajectoryKind::Linear => ma(self.base, t, self.delta),
            TrajectoryKind::LinearStop => {
                if self.duration_ms <= 0 || elapsed_ms <= 0 {
                    self.base
                } else if elapsed_ms >= self.duration_ms {
                    ma(self.base, (self.duration_ms as f32) * 0.001, self.delta)
                } else {
                    ma(self.base, t, self.delta)
                }
            }
            TrajectoryKind::Sine => {
                if self.duration_ms <= 0 {
                    self.base
                } else {
                    let phase = core::f32::consts::TAU
                        * (elapsed_ms.rem_euclid(self.duration_ms) as f32)
                        / (self.duration_ms as f32);
                    ma(self.base, crate::math::sin(phase), self.delta)
                }
            }
            TrajectoryKind::Gravity { accel } => {
                ma(ma(self.base, t, self.delta), 0.5 * t * t, accel)
            }
            TrajectoryKind::NonlinearStop => {
                if self.duration_ms <= 0 || elapsed_ms <= 0 {
                    self.base
                } else if elapsed_ms >= self.duration_ms {
                    ma(self.base, (self.duration_ms as f32) * 0.001, self.delta)
                } else {
                    let f = (elapsed_ms as f32) / (self.duration_ms as f32);
                    let eased = ((self.duration_ms as f32) * 0.001)
                        * crate::math::sin(core::f32::consts::FRAC_PI_2 * f);
                    ma(self.base, eased, self.delta)
                }
            }
        }
    }

    /// Velocity, units per second, at server time `at_ms` (stock
    /// `BG_EvaluateTrajectoryDelta` behavior, with the true sine
    /// derivative; see [`TrajectoryKind::Sine`]).
    pub fn velocity_at(&self, at_ms: i32) -> Vec3 {
        let elapsed_ms = at_ms.wrapping_sub(self.time_ms);
        let t = (elapsed_ms as f32) * 0.001;
        match self.kind {
            TrajectoryKind::Stationary | TrajectoryKind::Interpolate => [0.0; 3],
            TrajectoryKind::Linear => self.delta,
            TrajectoryKind::LinearStop => {
                if self.duration_ms > 0 && elapsed_ms >= 0 && elapsed_ms <= self.duration_ms {
                    self.delta
                } else {
                    [0.0; 3]
                }
            }
            TrajectoryKind::Sine => {
                if self.duration_ms <= 0 {
                    [0.0; 3]
                } else {
                    let phase = core::f32::consts::TAU
                        * (elapsed_ms.rem_euclid(self.duration_ms) as f32)
                        / (self.duration_ms as f32);
                    let omega = core::f32::consts::TAU / ((self.duration_ms as f32) * 0.001);
                    scale(self.delta, omega * crate::math::cos(phase))
                }
            }
            TrajectoryKind::Gravity { accel } => ma(self.delta, t, accel),
            TrajectoryKind::NonlinearStop => {
                if self.duration_ms > 0 && elapsed_ms >= 0 && elapsed_ms < self.duration_ms {
                    let f = (elapsed_ms as f32) / (self.duration_ms as f32);
                    scale(
                        self.delta,
                        core::f32::consts::FRAC_PI_2
                            * crate::math::cos(core::f32::consts::FRAC_PI_2 * f),
                    )
                } else {
                    [0.0; 3]
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Trajectory, TrajectoryKind};
    use crate::Vec3;

    fn tr(
        kind: TrajectoryKind,
        time_ms: i32,
        duration_ms: i32,
        base: Vec3,
        delta: Vec3,
    ) -> Trajectory {
        Trajectory {
            kind,
            time_ms,
            duration_ms,
            base,
            delta,
        }
    }

    fn close(a: Vec3, b: Vec3, eps: f32) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() <= eps, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn stationary_and_interpolate_hold_base_with_zero_velocity() {
        for kind in [TrajectoryKind::Stationary, TrajectoryKind::Interpolate] {
            let t = tr(kind, 1000, 500, [1.0, 2.0, 3.0], [9.0, 9.0, 9.0]);
            for at in [-1000, 0, 1000, 1500, i32::MAX] {
                assert_eq!(t.position_at(at), [1.0, 2.0, 3.0]);
                assert_eq!(t.velocity_at(at), [0.0; 3]);
            }
        }
    }

    #[test]
    fn linear_extrapolates_both_ways() {
        let t = tr(
            TrajectoryKind::Linear,
            1000,
            0,
            [0.0; 3],
            [100.0, -50.0, 25.0],
        );
        assert_eq!(t.position_at(500), [-50.0, 25.0, -12.5]);
        assert_eq!(t.position_at(1000), [0.0; 3]);
        assert_eq!(t.position_at(3000), [200.0, -100.0, 50.0]);
        for at in [0, 1000, 9999] {
            assert_eq!(t.velocity_at(at), [100.0, -50.0, 25.0]);
        }
    }

    #[test]
    fn linear_stop_holds_before_start_and_after_stop() {
        let t = tr(
            TrajectoryKind::LinearStop,
            1000,
            2000,
            [10.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
        );
        assert_eq!(t.position_at(500), [10.0, 0.0, 0.0]);
        assert_eq!(t.velocity_at(500), [0.0; 3]);
        assert_eq!(t.position_at(1000), [10.0, 0.0, 0.0]);
        assert_eq!(t.velocity_at(1000), [100.0, 0.0, 0.0]);
        assert_eq!(t.position_at(2000), [110.0, 0.0, 0.0]);
        assert_eq!(t.position_at(3000), [210.0, 0.0, 0.0]);
        assert_eq!(t.velocity_at(3000), [100.0, 0.0, 0.0]);
        assert_eq!(t.position_at(9000), [210.0, 0.0, 0.0]);
        assert_eq!(t.velocity_at(3001), [0.0; 3]);
        for duration_ms in [0, -5] {
            let t = tr(
                TrajectoryKind::LinearStop,
                1000,
                duration_ms,
                [10.0, 0.0, 0.0],
                [100.0, 0.0, 0.0],
            );
            assert_eq!(t.position_at(5000), [10.0, 0.0, 0.0]);
            assert_eq!(t.velocity_at(5000), [0.0; 3]);
        }
    }

    #[test]
    fn sine_oscillates_with_true_derivative() {
        let t = tr(
            TrajectoryKind::Sine,
            0,
            4000,
            [0.0, 10.0, 0.0],
            [8.0, 0.0, 0.0],
        );
        close(t.position_at(0), [0.0, 10.0, 0.0], 1e-6);
        close(
            t.velocity_at(0),
            [8.0 * core::f32::consts::TAU / 4.0, 0.0, 0.0],
            1e-5,
        );
        close(t.position_at(1000), [8.0, 10.0, 0.0], 1e-5);
        close(t.velocity_at(1000), [0.0; 3], 1e-5);
        close(t.position_at(2000), [0.0, 10.0, 0.0], 1e-5);
        close(t.position_at(3000), [-8.0, 10.0, 0.0], 1e-5);
        close(t.position_at(-1000), [-8.0, 10.0, 0.0], 1e-5);
        close(t.position_at(5000), t.position_at(1000), 1e-5);
        // Three hours in, a 1 s period still evaluates exactly as
        // the same point in the first period: elapsed time is
        // reduced modulo the period in integer milliseconds, so no
        // large phase is ever formed.
        let hourly = tr(TrajectoryKind::Sine, 0, 1000, [0.0; 3], [8.0, 0.0, 0.0]);
        let three_hours = 3 * 60 * 60 * 1000;
        assert_eq!(
            hourly.position_at(three_hours + 250),
            hourly.position_at(250)
        );
        close(hourly.position_at(three_hours + 250), [8.0, 0.0, 0.0], 1e-5);
        assert_eq!(
            hourly.velocity_at(three_hours + 250),
            hourly.velocity_at(250)
        );
        let still = tr(TrajectoryKind::Sine, 0, 0, [1.0, 2.0, 3.0], [8.0, 0.0, 0.0]);
        assert_eq!(still.position_at(1000), [1.0, 2.0, 3.0]);
        assert_eq!(still.velocity_at(1000), [0.0; 3]);
    }

    #[test]
    fn gravity_uses_caller_accel_along_any_axis() {
        let t = tr(
            TrajectoryKind::Gravity {
                accel: [0.0, 0.0, -800.0],
            },
            0,
            0,
            [0.0; 3],
            [0.0, 0.0, 400.0],
        );
        assert_eq!(t.velocity_at(500), [0.0; 3]);
        assert_eq!(t.position_at(500), [0.0, 0.0, 100.0]);
        assert_eq!(t.position_at(1000), [0.0; 3]);
        assert_eq!(t.position_at(-500), [0.0, 0.0, -300.0]);
        let sideways = tr(
            TrajectoryKind::Gravity {
                accel: [0.0, -800.0, 0.0],
            },
            0,
            0,
            [1.0, 2.0, 3.0],
            [0.0, 400.0, 0.0],
        );
        assert_eq!(sideways.position_at(500), [1.0, 102.0, 3.0]);
        let free = tr(
            TrajectoryKind::Gravity { accel: [0.0; 3] },
            100,
            0,
            [1.0, 2.0, 3.0],
            [10.0, 20.0, 30.0],
        );
        let linear = tr(
            TrajectoryKind::Linear,
            100,
            0,
            [1.0, 2.0, 3.0],
            [10.0, 20.0, 30.0],
        );
        for at in [0, 100, 1100] {
            assert_eq!(
                free.position_at(at).map(f32::to_bits),
                linear.position_at(at).map(f32::to_bits)
            );
            assert_eq!(free.velocity_at(at), linear.velocity_at(at));
        }
    }

    #[test]
    fn nonlinear_stop_eases_to_rest() {
        let t = tr(
            TrajectoryKind::NonlinearStop,
            1000,
            1000,
            [0.0; 3],
            [100.0, 0.0, 0.0],
        );
        assert_eq!(t.position_at(500), [0.0; 3]);
        assert_eq!(t.velocity_at(500), [0.0; 3]);
        assert_eq!(t.position_at(1000), [0.0; 3]);
        close(
            t.velocity_at(1000),
            [100.0 * core::f32::consts::FRAC_PI_2, 0.0, 0.0],
            1e-4,
        );
        assert_eq!(t.position_at(2000), [100.0, 0.0, 0.0]);
        assert_eq!(t.velocity_at(2000), [0.0; 3]);
        assert_eq!(t.position_at(5000), [100.0, 0.0, 0.0]);
        assert_eq!(t.velocity_at(5000), [0.0; 3]);
        let mut last = f32::NEG_INFINITY;
        for at in (1000..=2000).step_by(50) {
            let x = t.position_at(at)[0];
            assert!(x >= last, "not monotonic at {at}");
            last = x;
        }
        let still = tr(
            TrajectoryKind::NonlinearStop,
            0,
            0,
            [1.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
        );
        assert_eq!(still.position_at(1000), [1.0, 0.0, 0.0]);
        assert_eq!(still.velocity_at(1000), [0.0; 3]);
    }

    #[test]
    fn velocity_matches_finite_difference_of_position() {
        let kinds = [
            TrajectoryKind::Linear,
            TrajectoryKind::LinearStop,
            TrajectoryKind::Sine,
            TrajectoryKind::Gravity {
                accel: [0.0, 0.0, -800.0],
            },
            TrajectoryKind::NonlinearStop,
        ];
        for kind in kinds {
            let t = tr(kind, 0, 4000, [1.0, 2.0, 3.0], [30.0, -20.0, 400.0]);
            for at in [250, 1000, 2000, 3500] {
                let ahead = t.position_at(at + 1);
                let behind = t.position_at(at - 1);
                let fd = [
                    (ahead[0] - behind[0]) / 0.002,
                    (ahead[1] - behind[1]) / 0.002,
                    (ahead[2] - behind[2]) / 0.002,
                ];
                // Tolerance is the f32 position quantization over the 2 ms
                // difference window, not derivative error.
                close(fd, t.velocity_at(at), 0.5);
            }
        }
    }

    #[test]
    fn elapsed_time_wraps_across_i32_max() {
        let t = tr(
            TrajectoryKind::Linear,
            i32::MAX - 500,
            0,
            [0.0; 3],
            [100.0, 0.0, 0.0],
        );
        assert_eq!(t.position_at(i32::MIN + 499), [100.0, 0.0, 0.0]);
        assert_eq!(t.position_at(i32::MAX - 500), [0.0; 3]);
    }
}
