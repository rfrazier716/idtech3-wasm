//! Determinism: the same inputs give the same scene calls and state.
//!
//! The crate has no clocks, randomness or statics; these cases pin it
//! by running each surface twice and comparing recorded output bit for
//! bit.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: a seeded effect session (pool, fragments, billboards, ribbons, marks) run twice into fresh RecordingScenes: identical call vectors, f32 by bits"]
fn same_frames_same_polys() {}

#[test]
#[ignore = "fill: the same fragment stepped at 8 ms and 50 ms frames reports identical free-flight origins at shared times"]
fn frame_rate_does_not_move_free_flight() {}
