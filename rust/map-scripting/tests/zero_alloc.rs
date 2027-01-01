//! Steady-state allocation (slice 8b): once loaded, tick and emit
//! allocate nothing while cursors, waits and commands stay under
//! their limits (counting global allocator in this test binary).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8b: after warm-up, 1,000 ticks of the consumer map with periodic emits perform zero allocations"]
fn tick_and_emit_allocate_nothing_in_steady_state() {}
