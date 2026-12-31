//! Layer 1: angular chase damping, the stock swing.
//!
//! An angle (a torso yaw following the view, a head turning, a turret
//! barrel tracking) that should not snap to its destination: it stays
//! put inside a deadzone, starts swinging once the destination leaves
//! the deadzone, moves at a speed that ramps with distance, stops when
//! it arrives, and is never more than a clamp tolerance behind. The
//! game owns one [`SwingAngle`] per chasing angle and decides the
//! destination and the tolerances (stock torso yaw: 25 degrees swing,
//! 90 clamp; legs: 40 and 90; pitch: 15 and 30, all at 0.3 degrees per
//! millisecond scaled by the game's own speed rules). Which angles
//! chase which is game policy.
//!
//! Kept stock behavior, each with a case in `tests/swing.rs`:
//!
//! - not swinging: starts only when `abs(angle_subtract(angle, dest))`
//!   exceeds `swing_tolerance_deg`;
//! - swinging: speed multiplier 0.5 under half the tolerance, 1 under
//!   the tolerance, 2 beyond; the step is `dt_ms * multiplier * speed`;
//!   reaching or passing the destination lands on it (the stock
//!   `angle + swing` expression, so within one angle quantum of the
//!   destination) and stops swinging;
//! - every result goes through the stock 16-bit quantizing
//!   [`deterministic_math::angle_mod`], so the angle lives on the short
//!   circle as stock does;
//! - after the step, a destination more than `clamp_tolerance_deg`
//!   away pulls the angle to `dest -/+ (clamp_tolerance_deg - 1)`.

/// One chasing angle, game-owned.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SwingAngle {
    /// The current angle in degrees, on the short circle after any step.
    pub angle_deg: f32,
    /// Whether the angle is moving toward its destination.
    pub swinging: bool,
}

/// How an angle chases. The game's numbers, never defaults here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingParams {
    /// Deadzone half-width that starts a swing, degrees.
    pub swing_tolerance_deg: f32,
    /// The furthest the angle may lag, degrees.
    pub clamp_tolerance_deg: f32,
    /// Base speed, degrees per millisecond.
    pub speed_deg_per_ms: f32,
}

/// Steps `state` toward `dest_deg` over `dt_ms` milliseconds and
/// returns the new angle (also left in `state.angle_deg`). Any finite
/// inputs; a non-finite destination or parameter gives a NaN-free but
/// unspecified angle on the short circle (through `angle_mod`'s NaN
/// rule). `dt_ms <= 0` still applies the clamp.
pub fn step_swing_angle(
    state: &mut SwingAngle,
    dest_deg: f32,
    dt_ms: i32,
    params: &SwingParams,
) -> f32 {
    use deterministic_math::{angle_mod, angle_subtract};
    if dt_ms > 0 {
        let swing = angle_subtract(state.angle_deg, dest_deg);
        if !state.swinging && swing.abs() > params.swing_tolerance_deg {
            state.swinging = true;
        }
        if state.swinging {
            let scale = if swing.abs() < params.swing_tolerance_deg * 0.5 {
                0.5
            } else if swing.abs() < params.swing_tolerance_deg {
                1.0
            } else {
                2.0
            };
            // Signed toward the destination: swing is angle - dest, so
            // a positive swing moves the angle down.
            let step = dt_ms as f32 * scale * params.speed_deg_per_ms;
            if step.abs() >= swing.abs() {
                // Stock: AngleMod(angle + AngleSubtract(dest, angle)).
                state.angle_deg = angle_mod(state.angle_deg - swing);
                state.swinging = false;
            } else if swing > 0.0 {
                state.angle_deg = angle_mod(state.angle_deg - step);
            } else {
                state.angle_deg = angle_mod(state.angle_deg + step);
            }
        }
    }
    let lag = angle_subtract(dest_deg, state.angle_deg);
    if lag > params.clamp_tolerance_deg {
        state.angle_deg = angle_mod(dest_deg - (params.clamp_tolerance_deg - 1.0));
    } else if lag < -params.clamp_tolerance_deg {
        state.angle_deg = angle_mod(dest_deg + (params.clamp_tolerance_deg - 1.0));
    }
    state.angle_deg
}
