//! Steady-state stepping and submission allocate nothing once pools
//! and scratch are reserved. A thread-local counting allocator (the
//! world-entities/collision precedent) pins it in this test binary
//! only; the RecordingScene's call log is pre-reserved.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: after warmup: EffectPool spawn/step with children, step_fragment, DepthOrder sort, emit_billboard, emit_ribbon, RibbonTrail push/expire/emit and MarkPool add/submit make zero allocations"]
fn steady_state_allocates_nothing() {}
