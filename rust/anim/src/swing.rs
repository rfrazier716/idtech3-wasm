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
//!   reaching or passing the destination lands on it exactly and stops
//!   swinging;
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
    let _ = (state, dest_deg, dt_ms, params);
    todo!(
        "fill: start test with angle_subtract(angle, dest); ramp 0.5/1/2; \
         move = dt as f32 * scale * +-speed, land exactly and stop; angle_mod(angle + move); \
         clamp with angle_subtract(dest, angle) against clamp tolerance minus 1"
    )
}
