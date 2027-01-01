//! Fade and scale curves.
//!
//! Oracles: `oracle_fade` transcribes the `c` computations in
//! `CG_AddMoveScaleFade`, `CG_AddScaleFade` and `CG_AddFadeRGB`
//! (`engine/code/cgame/cg_localents.c`) with `lifeRate` as
//! `CG_SmokePuff` sets it (`engine/code/cgame/cg_effects.c`), in f32;
//! `oracle_puff_radius` and `oracle_alpha_byte` transcribe
//! `le->radius * (1.0 - c) + 8` and `0xff * c * le->color[3]`.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: seeded start/end/now with start <= now < end: FadeCurve::linear(start, end).sample(now) equals the oracle's (end - now) * lifeRate bit for bit"]
fn linear_matches_life_rate_bits() {}

#[test]
#[ignore = "fill: seeded fade-in curves: inside the ramp the stock 1 - (fadeIn - now)/(fadeIn - start) bits, after it lifeRate over end - fadeIn, both bit for bit"]
fn fade_in_matches_stock_bits() {}

#[test]
#[ignore = "fill: fade_out_ms shorter than the remaining life: 1.0 until end - fade_out_ms, then linear to 0; fade_in_ms <= 0 and fade_out_ms <= 0 never divide"]
fn general_window_holds_then_fades() {}

#[test]
#[ignore = "fill: now before start and after end sample 0.0..=1.0 (no negative or >1 values stock would have produced)"]
fn clamps_outside_the_curve() {}

#[test]
#[ignore = "fill: expired(now) == (now >= end) including now == end, and across i32 wrap for curves shorter than 2^31 ms"]
fn expired_is_stock_end_test() {}

#[test]
#[ignore = "fill: ScaleCurve { base: 8.0, growth: r }.at(c) equals the oracle radius bit for bit for seeded r and c"]
fn puff_radius_matches_stock_bits() {}

#[test]
#[ignore = "fill: fade_byte(c, a) equals the oracle's byte for seeded in-range c and a; out-of-range values saturate"]
fn alpha_byte_matches_stock() {}
