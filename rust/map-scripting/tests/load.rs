//! Load-time compilation and validation (slice 8a).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8a: from_pairs over the STOCK_LUMP records (walked with world_entities::parse_entity_lump) reads targetname, target, scriptname and on_<event>; origins carry lump index and byte offset; other keys ignored"]
fn lump_pairs_yield_bindings_with_offsets() {}

#[test]
#[ignore = "fill 8a: TARGET and target both read; a duplicate target keeps the last (G_ParseField order); duplicate on_ keys all bind"]
fn lump_keys_case_insensitive_last_target_wins() {}

#[test]
#[ignore = "fill 8a: COMPANION loads into AuthoredScript with every AuthoredOp kind, in document order"]
fn companion_parses_every_step_kind() {}

#[test]
#[ignore = "fill 8a: a string wait_ms, a missing steps, an unknown step key: Shape with the value's byte offset"]
fn companion_shape_errors_point_at_the_value() {}

#[test]
#[ignore = "fill 8a: one unknown action among valid data: Err(Rejected(report)) listing every finding in source order"]
fn strict_rejects_any_error_with_full_report() {}

#[test]
#[ignore = "fill 8a: an error in step 3 drops the whole sequence and the handlers naming it; dropped counts reported; other sequences run"]
fn lenient_drops_whole_sequence_never_a_step() {}

#[test]
#[ignore = "fill 8a: deprecated alias, unknown extra argument, empty group, zero-delay cycle: loaded with Warning diagnostics"]
fn warnings_load_under_strict() {}

#[test]
#[ignore = "fill 8a: missing required, wrong kind, out of range, non-finite float, unknown enum name, over-long label: each its DiagnosticKind with origin"]
fn arguments_checked_against_schema() {}

#[test]
#[ignore = "fill 8a: Add on Bits, bit index 32, Set outside min..=max, unknown register, duplicate register: BadRegisterOp/UnknownRegister/DuplicateRegister"]
fn register_ops_checked_against_kind_and_bounds() {}

#[test]
#[ignore = "fill 8a: skip_to and branch_if to a later label compile to its step index; to an earlier label is BackwardBranch; unknown or duplicate label errors"]
fn labels_resolve_forward_only() {}

#[test]
#[ignore = "fill 8a: wait_ms -1 and wait_range [5, 1] are errors; wait_range [3, 3] loads"]
fn negative_wait_and_bad_range_refused() {}

#[test]
#[ignore = "fill 8a: requires 1.3 against game 1.2 is VersionRejected; lump-only scripts have no requirement"]
fn version_gate_uses_accepts() {}

#[test]
#[ignore = "fill 8a: groups in first-mention order, sequences in source order, registers per scope in declaration order; companion entity names match scriptname before targetname; an unknown entity name is UnknownEntityName"]
fn names_resolve_once_to_dense_ids() {}

#[test]
#[ignore = "fill 8a: each RuntimeLimits capacity exceeded by one is LimitExceeded naming it"]
fn limits_enforced_at_load() {}

#[test]
#[ignore = "fill 8a: loop_a <-> loop_b relays with no wait: ZeroDelayCycle warning naming both; adding wait_ms 100 to one clears it"]
fn zero_delay_cycle_detected() {}

#[test]
#[ignore = "fill 8a: companion_path(\"q3dm17\") is maps/q3dm17.script.json; a fake contracts::Vfs serves it and the load matches the inline bytes"]
fn companion_from_vfs_path() {}

#[test]
#[ignore = "fill 8a: the MapScripting outlives the lump and companion buffers (they are dropped before the first tick)"]
fn load_copies_everything() {}
