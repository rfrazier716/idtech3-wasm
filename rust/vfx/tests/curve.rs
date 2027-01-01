//! Fade and scale curves.
//!
//! Oracles transcribe the `c` computations in `CG_AddMoveScaleFade`,
//! `CG_AddScaleFade` and `CG_AddFadeRGB`
//! (`engine/code/cgame/cg_localents.c`) with `lifeRate` as
//! `CG_SmokePuff` sets it (`engine/code/cgame/cg_effects.c`), in f32;
//! `oracle_puff_radius` and `oracle_alpha_byte` transcribe
//! `le->radius * (1.0 - c) + 8` and `0xff * c * le->color[3]`.

mod common;

use common::lcg;
use vfx::{FadeCurve, ScaleCurve, fade_byte};

/// Stock `c = (le->endTime - cg.time) * le->lifeRate` with
/// `lifeRate = 1.0 / (le->endTime - le->startTime)`.
fn oracle_linear_c(start: i32, end: i32, now: i32) -> f32 {
    let life_rate = 1.0f32 / (end - start) as f32;
    (end - now) as f32 * life_rate
}

/// Stock fade-in arm of CG_AddMoveScaleFade, then lifeRate over
/// `endTime - fadeInTime` (CG_SmokePuff's fade-in lifeRate).
fn oracle_fade_in_c(start: i32, fade_in_time: i32, end: i32, now: i32) -> f32 {
    if fade_in_time > start && now < fade_in_time {
        1.0 - (fade_in_time - now) as f32 / (fade_in_time - start) as f32
    } else {
        let life_rate = 1.0f32 / (end - fade_in_time) as f32;
        (end - now) as f32 * life_rate
    }
}

fn oracle_puff_radius(radius: f32, c: f32) -> f32 {
    radius * (1.0 - c) + 8.0
}

fn oracle_alpha_byte(c: f32, alpha: f32) -> u8 {
    (255.0f32 * c * alpha) as u8
}

#[test]
fn linear_matches_life_rate_bits() {
    let mut state = 0xc0ffee_u64;
    for _ in 0..20_000 {
        let start = (lcg(&mut state) % 100_000) as i32;
        let span = 1 + (lcg(&mut state) % 20_000) as i32;
        let end = start + span;
        let now = start + (lcg(&mut state) % span as u64) as i32;
        let got = FadeCurve::linear(start, end).sample(now);
        let want = oracle_linear_c(start, end, now).clamp(0.0, 1.0);
        assert_eq!(got.to_bits(), want.to_bits(), "{start} {end} {now}");
    }
}

#[test]
fn fade_in_matches_stock_bits() {
    let mut state = 0xfade_u64;
    for _ in 0..20_000 {
        let start = (lcg(&mut state) % 100_000) as i32;
        let fade_in = 1 + (lcg(&mut state) % 2_000) as i32;
        let rest = 1 + (lcg(&mut state) % 20_000) as i32;
        let end = start + fade_in + rest;
        let now = start + (lcg(&mut state) % (fade_in + rest) as u64) as i32;
        let got = FadeCurve::fade_in_then_out(start, fade_in, end).sample(now);
        let want = oracle_fade_in_c(start, start + fade_in, end, now).clamp(0.0, 1.0);
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "{start} {fade_in} {end} {now}"
        );
    }
}

#[test]
fn general_window_holds_then_fades() {
    let curve = FadeCurve {
        start_ms: 1000,
        fade_in_ms: 0,
        fade_out_ms: 500,
        end_ms: 3000,
    };
    assert_eq!(curve.sample(1000), 1.0);
    assert_eq!(curve.sample(2499), 1.0);
    // At the window edge the stock lifeRate product applies.
    assert_eq!(
        curve.sample(2500).to_bits(),
        (500.0f32 * (1.0 / 500.0f32)).to_bits()
    );
    assert_eq!(curve.sample(2750), 0.5);
    assert_eq!(curve.sample(3000), 0.0);
    // Non-positive windows never divide.
    let no_fade = FadeCurve {
        start_ms: 0,
        fade_in_ms: -10,
        fade_out_ms: 0,
        end_ms: 100,
    };
    assert_eq!(no_fade.sample(0), 1.0);
    assert_eq!(no_fade.sample(99), 1.0);
    assert_eq!(no_fade.sample(100), 0.0);
    let negative_out = FadeCurve {
        fade_out_ms: -5,
        ..no_fade
    };
    assert_eq!(negative_out.sample(50), 1.0);
}

#[test]
fn clamps_outside_the_curve() {
    let curve = FadeCurve::linear(1000, 2000);
    for now in [-1_000_000, 0, 999] {
        assert_eq!(curve.sample(now), 0.0, "before start {now}");
    }
    for now in [2000, 2001, 1_000_000] {
        assert_eq!(curve.sample(now), 0.0, "at/after end {now}");
    }
    let mut state = 7u64;
    for _ in 0..10_000 {
        let start = (lcg(&mut state) % 10_000) as i32 - 5000;
        let curve = FadeCurve {
            start_ms: start,
            fade_in_ms: (lcg(&mut state) % 4000) as i32 - 1000,
            fade_out_ms: (lcg(&mut state) % 4000) as i32 - 1000,
            end_ms: start + (lcg(&mut state) % 4000) as i32,
        };
        let now = start + (lcg(&mut state) % 8000) as i32 - 2000;
        let c = curve.sample(now);
        assert!((0.0..=1.0).contains(&c), "{curve:?} {now} -> {c}");
    }
}

#[test]
fn expired_is_stock_end_test() {
    let curve = FadeCurve::linear(1000, 2000);
    assert!(!curve.expired(1999));
    assert!(curve.expired(2000));
    assert!(curve.expired(2001));
    // Across i32 wrap.
    let wrapped = FadeCurve::linear(i32::MAX - 100, (i32::MAX - 100).wrapping_add(500));
    assert!(!wrapped.expired(i32::MAX));
    assert!(!wrapped.expired(i32::MIN + 398));
    assert!(wrapped.expired(i32::MIN + 399));
    assert_eq!(
        wrapped.sample(i32::MAX),
        FadeCurve::linear(0, 500).sample(100)
    );
}

#[test]
fn puff_radius_matches_stock_bits() {
    let mut state = 0x9ff_u64;
    for _ in 0..20_000 {
        let radius = common::lcg_f32(&mut state, -100.0, 500.0);
        let c = common::lcg_f32(&mut state, 0.0, 1.0);
        let got = ScaleCurve {
            base: 8.0,
            growth: radius,
        }
        .at(c);
        assert_eq!(got.to_bits(), oracle_puff_radius(radius, c).to_bits());
    }
}

#[test]
fn alpha_byte_matches_stock() {
    let mut state = 0xa17a_u64;
    for _ in 0..20_000 {
        let c = common::lcg_f32(&mut state, 0.0, 1.0);
        let alpha = common::lcg_f32(&mut state, 0.0, 1.0);
        assert_eq!(fade_byte(c, alpha), oracle_alpha_byte(c, alpha));
    }
    // Out of range saturates; NaN is 0 (Rust cast), never a panic.
    assert_eq!(fade_byte(2.0, 1.0), 255);
    assert_eq!(fade_byte(-1.0, 1.0), 0);
    assert_eq!(fade_byte(f32::NAN, 1.0), 0);
    assert_eq!(fade_byte(f32::INFINITY, 1.0), 255);
}
