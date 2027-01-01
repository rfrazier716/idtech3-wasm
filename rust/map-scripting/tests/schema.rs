//! Schema versions and validated parameters.
//!
//! No stock oracle: schemas are this crate's own (ET's typo-tolerant
//! string actions are what it replaces, not a spec).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8a: game 1.2 accepts maps 1.0, 1.2; rejects 1.3, 0.9, 2.0"]
fn version_accepts_same_major_and_not_newer_minor() {}

#[test]
#[ignore = "fill 8a: each getter returns the loaded value at its schema index; defaults filled for omitted params"]
fn validated_params_typed_getters_follow_schema_order() {}

#[test]
#[ignore = "fill 8a: int() on a Float slot panics with the index in the message"]
fn validated_params_kind_mismatch_panics_naming_index() {}

#[test]
#[ignore = "fill 8a: str() returns the copied label bytes after the companion buffer is dropped"]
fn str_param_borrows_the_map_pool() {}
