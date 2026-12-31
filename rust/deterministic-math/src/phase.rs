//! Periodic phase from integer time.
//!
//! [`crate::sin`] and [`crate::cos`] promise their bound only up to
//! `2^16` radians. Anything periodic in server time (a rotating mover,
//! a bobber, a pendulum, a looping animation) reaches far past that
//! after hours, so the reduction must happen in integer time, before a
//! float phase exists. This is that reduction, written once.

/// The phase, in radians in `[0, 2 pi)`, of `elapsed_ms` into a cycle
/// of `period_ms`.
///
/// Reduction is exact integer arithmetic:
/// `r = elapsed_ms.rem_euclid(period_ms as i64)`, so any `i64` elapsed
/// time (hours, days, a wrapped server clock widened by the caller)
/// gives the same phase as the equivalent elapsed time inside the
/// first period, bit for bit. Then, in `f64`, every step a single IEEE
/// 754 operation in this order: `(r as f64 / period_ms as f64) * TAU`,
/// and one cast to `f32`. The cast can round a value just below
/// `2 pi` up to `TAU as f32`; callers feed the result to
/// [`crate::sin_cos`], where that is harmless.
///
/// A `period_ms` of 0 gives `0.0` (nothing cycles); callers that treat
/// a zero period as stationary check before calling, as `sync`'s sine
/// trajectory does. Negative `elapsed_ms` is fine: `rem_euclid` is
/// never negative.
pub fn periodic_phase(elapsed_ms: i64, period_ms: u32) -> f32 {
    if period_ms == 0 {
        return 0.0;
    }
    let r = elapsed_ms.rem_euclid(period_ms as i64);
    ((r as f64 / period_ms as f64) * core::f64::consts::TAU) as f32
}
