//! Determinism proof, the leaf's shape: FNV-1a digests of output bits
//! over fixed input tables, constants recorded at fill, plus
//! server/client agreement from independently loaded copies.
//!
//! The digests pin native bits. The fill also runs this file once on a
//! wasm runtime (wasm32-wasip1 under wasmtime, if the target can be
//! installed here) and records whether the constants match there; if
//! it cannot, the evidence says so rather than claiming cross-target
//! agreement.
//!
//! Scaffold: every case is a fill point.

mod common;

#[test]
#[ignore = "fill: digest of LerpFrame fields over a fixed clip table, time sweep and speed scales; constant recorded at fill"]
fn timeline_digest_pinned() {}

#[test]
#[ignore = "fill: digest of step_swing_angle over a fixed destination/dt table; constant recorded at fill"]
fn swing_digest_pinned() {}

#[test]
#[ignore = "fill: digest of pose locals and model transforms for each fixture rig over a layer and time table; constant recorded at fill"]
fn pose_digest_pinned() {}

#[test]
#[ignore = "fill: digest of palettes, sockets and hit boxes over the same table; constant recorded at fill"]
fn outputs_digest_pinned() {}

#[test]
#[ignore = "fill: server and client load the same blobs separately, evaluate the same cursors at the same times, and get bitwise equal hit boxes, sockets and palettes"]
fn server_and_client_agree_bitwise() {}

#[test]
#[ignore = "fill: a cursor first seen mid-clip (late join) evaluates bitwise equal to one stepped from the start"]
fn late_join_matches_continuous_play() {}
