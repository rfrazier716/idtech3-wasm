//! Entity-lump walking: the stock tokenizer and `G_ParseSpawnVars`.
//!
//! Oracle: `oracle_parse` in this file, a line-for-line transcription
//! of `COM_ParseExt` (the `#else` branch of
//! `engine/code/qcommon/q_shared.c`, signed-char compares), the
//! `G_GET_ENTITY_TOKEN` return rule in `engine/code/server/sv_game.c`,
//! and `G_ParseSpawnVars` / `G_AddSpawnVarToken` in
//! `engine/code/game/g_spawn.c`, collecting owned pairs or the
//! `G_Error` point. Every case compares the crate's records or fault
//! against it.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 5a: worldspawn plus doors, train, corners, trigger_push and target_position from common::STOCK_LUMP: indices, offsets, pairs in order"]
fn walks_stock_map_lump() {}

#[test]
#[ignore = "fill 5a: b\"\", spaces, newlines, comments only, high bytes only: no record, no fault"]
fn empty_and_whitespace_only_lumps_yield_nothing() {}

#[test]
#[ignore = "fill 5a: // to end of line, /* */ across lines, unterminated /* runs to end; comment markers inside quotes are kept"]
fn comments_are_skipped_between_tokens() {}

#[test]
#[ignore = "fill 5a: spaces, braces, // and high bytes inside quotes kept; no escapes; an unterminated quote runs to the end"]
fn quoted_tokens_keep_everything_but_the_quote() {}

#[test]
#[ignore = "fill 5a: braces and quotes do not split a word (key{ and a\"b are one token); signed-char high bytes end a word"]
fn unquoted_words_end_at_whitespace_only() {}

#[test]
#[ignore = "fill 5a: bytes after a NUL are never read, inside or outside quotes"]
fn lump_ends_at_first_nul() {}

#[test]
#[ignore = "fill 5a: a 5000-byte key and value keep the first 1023 bytes and the walk continues after them"]
fn tokens_cap_at_1023_bytes() {}

#[test]
#[ignore = "fill 5a: {abc and quoted \"{\" open; a key }x closes; a value starting with } is MissingValue at its offset"]
fn first_byte_brace_rules() {}

#[test]
#[ignore = "fill 5a: ExpectedOpenBrace, UnterminatedEntity (before key, before value), MissingValue: earlier records Ok, one Err, then None forever"]
fn faults_name_the_offset_and_fuse() {}

#[test]
#[ignore = "fill 5a: \"\" as key and value is the empty string; as the opening token it is ExpectedOpenBrace"]
fn empty_quoted_token_is_a_token() {}

#[test]
#[ignore = "fill 5a: duplicate keys in any case: get answers the first (G_SpawnString), get_last the last (G_ParseField order)"]
fn get_is_first_match_get_last_is_last() {}

#[test]
#[ignore = "fill 5a: 65 pairs and 4097 chars (len + 1 per token) fault only under LumpLimits::STOCK, at the entity's opening offset; 64 and 4096 pass"]
fn stock_limits_are_opt_in() {}

#[test]
#[ignore = "fill 5a: keys and values are subslices of the lump (pointer range check); no allocation needed to walk (pairs() on a Copy record)"]
fn records_borrow_the_lump() {}

#[test]
#[ignore = "fill 5a: seeded LCG: 20k random byte strings biased toward braces, quotes, slashes, stars, NUL, high bytes and whitespace; crate vs oracle_parse identical records and fault kind/offset; never panics"]
fn fuzz_never_panics_and_matches_oracle() {}

#[test]
#[ignore = "fill 5a: seeded byte flips, truncations and splices of STOCK_LUMP; same comparison"]
fn fuzz_mutated_stock_lump_matches_oracle() {}
