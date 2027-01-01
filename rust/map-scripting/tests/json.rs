//! The bounded JSON reader.
//!
//! Oracle: RFC 8259 grammar; conformance cases in the JSONTestSuite
//! naming (y_/n_) written by hand here.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8a: every value kind parses; each Json.offset is its first byte"]
fn accepts_rfc8259_values_with_offsets() {}

#[test]
#[ignore = "fill 8a: escapes n, quote, backslash, slash, u00e9 and a ud83d ude00 surrogate pair decode; lone surrogates are BadEscape"]
fn string_escapes_and_surrogate_pairs_decode() {}

#[test]
#[ignore = "fill 8a: each n_ case errors with the offset of the offending byte"]
fn rejects_trailing_commas_comments_leading_zeros_nan() {}

#[test]
#[ignore = "fill 8a: DuplicateKey at the second key's offset"]
fn rejects_duplicate_keys() {}

#[test]
#[ignore = "fill 8a: overlong, surrogate-range and truncated sequences are BadUtf8"]
fn rejects_invalid_utf8_in_strings() {}

#[test]
#[ignore = "fill 8a: nesting max_depth+1 is TooDeep, max_values+1 is TooManyValues, max_bytes+1 is TooLong; no stack overflow at 100k nested ["]
fn depth_value_and_size_limits_hold() {}

#[test]
#[ignore = "fill 8a: as_i32 accepts -2147483648..=2147483647 and refuses 2.0, 1e3, 2147483648; as_f32 refuses 1e39"]
fn integers_and_floats_convert() {}

#[test]
#[ignore = "fill 8a: 10k seeded mutations of COMPANION parse or error, never panic"]
fn seeded_byte_mutations_never_panic() {}
