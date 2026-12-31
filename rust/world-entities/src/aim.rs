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
    if !gravity.is_finite() || gravity <= 0.0 {
        return Err(AimFault::BadGravity);
    }
    if start.iter().chain(apex.iter()).any(|v| !v.is_finite()) {
        return Err(AimFault::NonFinite);
    }
    let height = apex[2] - start[2];
    if height <= 0.0 {
        return Err(AimFault::ApexNotAbove);
    }
    let time = deterministic_math::sqrt(height / (0.5 * gravity));
    let mut origin2 = [apex[0] - start[0], apex[1] - start[1], 0.0];
    let dist = vector_normalize_stock(&mut origin2);
    let forward = dist / time;
    origin2 = deterministic_math::scale(origin2, forward);
    origin2[2] = time * gravity;
    if origin2.iter().any(|v| !v.is_finite()) {
        return Err(AimFault::NonFinite);
    }
    Ok(origin2)
}

/// `VectorNormalize` (`q_math.c`) transcribed: the squared length, one
/// reciprocal square root through the leaf, the length rescaled by it.
/// A zero vector is left alone and returns 0.
fn vector_normalize_stock(v: &mut Vec3) -> f32 {
    let mut length = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if length != 0.0 {
        let ilength = 1.0 / deterministic_math::sqrt(length);
        length *= ilength;
        v[0] *= ilength;
        v[1] *= ilength;
        v[2] *= ilength;
    }
    length
}
