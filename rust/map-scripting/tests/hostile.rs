//! Hostile input (both slices): every input is accepted without
//! panicking, and work stays bounded.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8a: seeded random JSON-shaped documents load or report, never panic, under both policies"]
fn hostile_companions_never_panic() {}

#[test]
#[ignore = "fill 8a: non-UTF-8, 1023-byte, empty and brace-leading values in from_pairs report or bind, never panic"]
fn hostile_lump_values_never_panic() {}

#[test]
#[ignore = "fill 8b: seeded random emit graphs with zero waits: every emit returns with started <= max_dispatch_per_emit and steps <= max_steps_per_emit"]
fn hostile_graphs_stay_bounded() {}

#[test]
#[ignore = "fill 8b: times i32::MIN, i32::MAX, and due time overflow (time + wait past i32::MAX) never panic; overflow saturates the due time"]
fn extreme_times_never_panic() {}
