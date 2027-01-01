//! The serializable behavior catalog.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8a: export_catalog mirrors the registry: names, params, kinds, defaults, blocking, docs"]
fn catalog_lists_actions_aliases_events_in_id_order() {}

#[test]
#[ignore = "fill 8a: from_json(to_json(c)) == c for a catalog using every kind and default, float bounds included"]
fn json_round_trips_exactly() {}

#[test]
#[ignore = "fill 8a: the same registry always writes the same bytes; golden string for a two-action fixture"]
fn json_output_is_canonical_bytes() {}

#[test]
#[ignore = "fill 8a: format 2 is UnknownFormat with its offset; an extra key at every object level is ignored"]
fn unknown_format_rejected_unknown_keys_ignored() {}

#[test]
#[ignore = "fill 8a: a param kind given as a number reports Shape at that value's byte offset"]
fn shape_errors_carry_offsets() {}

#[test]
#[ignore = "fill 8a: 0.1f32 writes as 0.1 and reads back bit-identical; -0.0 keeps its sign"]
fn floats_use_shortest_round_trip_form() {}
