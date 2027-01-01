//! Lifetime curves: fade in, hold, fade out, and a scale driven by the
//! fade.
//!
//! C is the spec: the `c` computed in `CG_AddMoveScaleFade`,
//! `CG_AddScaleFade`, `CG_AddFallScaleFade` and `CG_AddFadeRGB`
//! (`engine/code/cgame/cg_localents.c`) with `lifeRate` as
//! `cg_effects.c` sets it (`1.0 / (endTime - fadeInTime)` or
//! `1.0 / (endTime - startTime)`), the alpha byte `0xff * c * alpha`,
//! and the puff radius `radius * (1.0 - c) + 8`.
//!
//! Not carried over: `lifeRate`, `fadeInTime` and `endTime` as loose
//! fields on every local entity, and the `+ 8` baked into the radius.
//! Here a [`FadeCurve`] holds four integer times and a [`ScaleCurve`]
//! holds the base and growth the game chooses (stock puffs are base
//! 8, growth = radius).
//!
//! Kept, bit for bit: the fade-in ramp
//! `1.0 - (fade_in_end - now) as f32 / (fade_in_end - start) as f32`
//! and the fade-out `(end - now) as f32 * (1.0 / window as f32)`, in
//! that operation order, so a game reproducing stock puffs gets stock
//! bytes. Stock never samples outside `start..end` (the entity is
//! freed at `end`); here the value is clamped to `0.0..=1.0` there.
//!
//! Time is integer milliseconds; differences use `wrapping_sub`, so a
//! curve shorter than 2^31 ms keeps working across server-time wrap.

/// A 0..=1 fade over integer-millisecond time.
///
/// `start_ms..start_ms + fade_in_ms` ramps up from 0 to 1 (no ramp when
/// `fade_in_ms <= 0`); the last `fade_out_ms` before `end_ms` ramp down
/// to 0 (no ramp when `fade_out_ms <= 0`, the fade holds at 1 until
/// `end_ms`); between the two it is 1. Stock `lifeRate` over the whole
/// remaining life is `fade_out_ms = end_ms - (start_ms + fade_in_ms)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FadeCurve {
    pub start_ms: i32,
    pub fade_in_ms: i32,
    pub fade_out_ms: i32,
    pub end_ms: i32,
}

impl FadeCurve {
    /// Stock `lifeRate` with no fade-in: fades linearly from 1 at
    /// `start_ms` to 0 at `end_ms`.
    pub const fn linear(start_ms: i32, end_ms: i32) -> Self {
        Self {
            start_ms,
            fade_in_ms: 0,
            fade_out_ms: end_ms.wrapping_sub(start_ms),
            end_ms,
        }
    }

    /// Stock fade-in then `lifeRate` over the rest: ramps up over
    /// `fade_in_ms`, then fades linearly to 0 at `end_ms`.
    pub const fn fade_in_then_out(start_ms: i32, fade_in_ms: i32, end_ms: i32) -> Self {
        Self {
            start_ms,
            fade_in_ms,
            fade_out_ms: end_ms.wrapping_sub(start_ms.wrapping_add(fade_in_ms)),
            end_ms,
        }
    }

    /// The fade at `now_ms`, clamped to `0.0..=1.0` (stock arithmetic
    /// inside the curve; module docs).
    pub fn sample(&self, now_ms: i32) -> f32 {
        let _ = now_ms;
        todo!("fill: stock fade-in / lifeRate arithmetic, clamped outside start..end")
    }

    /// Stock `cg.time >= le->endTime`: the effect should be removed.
    pub fn expired(&self, now_ms: i32) -> bool {
        let _ = now_ms;
        todo!("fill: now - end >= 0 under wrapping")
    }
}

/// A size driven by a fade: `growth * (1.0 - fade) + base`, the stock
/// puff expression in its operation order. Stock puffs are
/// `ScaleCurve { base: 8.0, growth: radius }`; a negative growth
/// shrinks as the effect fades.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleCurve {
    pub base: f32,
    pub growth: f32,
}

impl ScaleCurve {
    pub fn at(&self, fade: f32) -> f32 {
        let _ = fade;
        todo!("fill: growth * (1.0 - fade) + base")
    }
}

/// Stock `0xff * c * alpha` as a color byte (C's float-to-byte
/// conversion; out-of-range values saturate here, where C is
/// undefined).
pub fn fade_byte(fade: f32, alpha: f32) -> u8 {
    let _ = (fade, alpha);
    todo!("fill: (255.0 * fade * alpha) as u8")
}
