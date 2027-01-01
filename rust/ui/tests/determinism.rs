//! Determinism: the same inputs give the same draw calls and replies.
//!
//! The crate has no clocks, randomness or statics; these cases pin it
//! by running each surface twice and comparing recorded output bit for
//! bit.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: a fixed HUD and menu frame drawn twice into fresh RecordingDraws: identical Call vectors, f32 compared by bits"]
fn same_frame_same_calls() {}

#[test]
#[ignore = "fill: a seeded UiInput stream through focus, field, list, slider and stack twice from equal states: identical replies and states"]
fn same_input_stream_same_replies() {}

#[test]
#[ignore = "fill: drawing text and shapes allocates nothing (counting allocator in this test binary only)"]
fn no_alloc_in_draw_paths() {}
