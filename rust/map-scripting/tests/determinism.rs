//! Determinism (both slices).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8b: the consumer map under ticks of 50 ms and 25 ms gives the same call log times for waits whose due times fall on both grids"]
fn same_seed_same_run_across_tick_rates() {}

#[test]
#[ignore = "fill 8b: two runs with the same seed, inputs and times give identical call logs and reports"]
fn same_inputs_same_call_log() {}

#[test]
#[ignore = "fill 8a: loading the same sources twice gives identical dense ids and the same report"]
fn load_is_order_stable() {}
