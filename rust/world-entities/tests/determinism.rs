//! Determinism: fixed inputs give pinned bits.
//!
//! Each digest is FNV-1a 64 over the bits of a fixed input sweep. The
//! fill computes it once, checks the values against the C oracles in
//! the other test files, records the constant, and removes the
//! `#[ignore]`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 5a: stock and strict reads over a fixed string table, records of STOCK_LUMP"]
fn field_and_parse_digest_pinned() {}

#[test]
#[ignore = "fill 5a: mover_rider_delta and aim_at_apex over a fixed seeded sweep"]
fn rider_and_aim_digest_pinned() {}

#[test]
#[ignore = "fill 5b: 200 ticks of the common door/train/bobber/pendulum scene plus a fixed push sequence"]
fn mover_and_push_digest_pinned() {}

#[test]
#[ignore = "fill 5b: server mover updates, encoded as the test's own words and decoded, evaluate to the same bits on the client side at every tick"]
fn server_and_client_agree_on_mover_positions() {}
