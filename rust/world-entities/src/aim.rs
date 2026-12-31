//! The jump-pad launch solver.
//!
//! C is the spec: `AimAtTarget` in `engine/code/game/g_trigger.c`, run
//! as QVM code (all f32; `sqrt` is the engine trap, a correctly rounded
//! f32 square root, which [`deterministic_math::sqrt`] matches bit for
//! bit). Given the pad's launch point, the apex the leap must peak at,
//! and gravity, it returns the launch velocity:
//!
//! - `height = apex.z - start.z`, `time = sqrt(height / (0.5 * gravity))`.
//! - Horizontal: `apex - start` with z zeroed, normalized (the stock
//!   `VectorNormalize`, length kept), scaled by `length / time`.
//! - Vertical: `time * gravity`.
//!
//! Gravity is the game's scalar (stock passes `g_gravity`, 800 by
//! default), pulling along `-z`; the solver is stock-shaped and does not
//! take an arbitrary up axis. The launch point is the game's (stock uses
//! the trigger's bounds center).
//!
//! Edge cases. Stock removes the pad when `time` is exactly 0 and
//! otherwise writes whatever the arithmetic gives, NaN included; here
//! every case that would not produce a finite launch reaching the apex
//! is an error and nothing is written:
//!
//! - `height <= 0` (apex level with or below the start; stock: `time`
//!   0 removes the pad, negative gives NaN): [`AimFault::ApexNotAbove`].
//! - `gravity <= 0` or not finite (no leap peaks):
//!   [`AimFault::BadGravity`].
//! - Any non-finite input or result: [`AimFault::NonFinite`].
//! - Apex straight above the start (zero horizontal distance) is valid:
//!   the horizontal velocity is zero (stock `VectorNormalize` of a zero
//!   vector leaves it zero).

use crate::Vec3;

/// Why no launch velocity exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AimFault {
    /// The apex is not above the launch point.
    ApexNotAbove,
    /// Gravity is zero, negative or not finite.
    BadGravity,
    /// An input or the result is not finite.
    NonFinite,
}

/// The launch velocity that peaks at `apex` from `start` under
/// `gravity` (units per second squared, pulling along `-z`).
pub fn aim_at_apex(start: Vec3, apex: Vec3, gravity: f32) -> Result<Vec3, AimFault> {
    let _ = (start, apex, gravity);
    todo!("fill: transcribe AimAtTarget in f32 with deterministic_math::sqrt; faults first")
}
