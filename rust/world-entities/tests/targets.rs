//! `targetname` lookup.
//!
//! Oracle: a transcription of the `G_Find(from, FOFS(targetname),
//! name)` scan in `engine/code/game/g_utils.c` (case-insensitive
//! `Q_stricmp`, entity order) over the same entries.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 5a: three entities share a name: named yields them in insert order; first is the first"]
fn named_answers_in_insertion_order() {}

#[test]
#[ignore = "fill 5a: Door1 finds door1 and DOOR1; high bytes compare exactly"]
fn lookup_is_ascii_case_insensitive() {}

#[test]
#[ignore = "fill 5a: unknown name yields nothing; an inserted empty name is findable by empty"]
fn missing_and_empty_names() {}

#[test]
#[ignore = "fill 5a: targets from common::STOCK_LUMP: the train's corner chain resolves as the G_Find oracle walks it"]
fn index_built_from_stock_lump_resolves_train_path() {}

#[test]
#[ignore = "fill 5a: clear then reinsert for a second map; len and is_empty track"]
fn clear_keeps_working() {}
