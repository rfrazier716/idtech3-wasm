//! Typed field reads: stock (QVM bg_lib) and strict, angles and movedir.
//!
//! Oracles: `oracle_atoi`, `oracle_atof`, `oracle_underscore_atof` and
//! `oracle_sscanf_vec3` in this file transcribe `atoi`, `atof`,
//! `_atof` and `sscanf` from `engine/code/game/bg_lib.c` line for line
//! with every `double` as `f32` (q3lcc's double is 4 bytes,
//! `engine/code/tools/lcc/src/bytecode.c`) and QVM wrapping integers.
//! `oracle_set_movedir` transcribes `G_SetMovedir`
//! (`engine/code/game/g_utils.c`) over the leaf `angles_to_axis`;
//! `oracle_parse_fields` transcribes the `angles`/`angle` cases of
//! `G_ParseField` (`engine/code/game/g_spawn.c`).
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill 5a: table: \"\", \" 42\", \"+7\", \"-13x\", \"abc\", \"\\x80 5\", \"2147483648\" (wraps), \"99999999999\" (wraps), \"1e3\""]
fn i32_stock_matches_bg_lib_atoi() {}

#[test]
#[ignore = "fill 5a: table plus 50k seeded decimal strings: bit-identical to oracle_atof; \".5\" is 0.5, \"1e3\" is 1, \"inf\" is 0, \"-0\" is -0.0"]
fn f32_stock_matches_bg_lib_atof_bits() {}

#[test]
#[ignore = "fill 5a: \"1 2 3\", \"1 2\" (z 0), \"\" (all 0), \".5 1 2\" (all 0), \"1,2,3\", tabs, extra numbers ignored; 20k seeded strings bit-identical"]
fn vec3_stock_matches_bg_lib_sscanf_bits() {}

#[test]
#[ignore = "fill 5a: \"-1\" is all bits, \"4\" is 4, \"x\" is 0"]
fn spawnflags_stock_is_atoi_bits() {}

#[test]
#[ignore = "fill 5a: accepts \" -12 \", \"+0\"; rejects \"\" (Empty), \"12x\" (Unexpected at 2), \"2147483648\" (OutOfRange), \"1.0\""]
fn i32_strict_accepts_clean_rejects_rest() {}

#[test]
#[ignore = "fill 5a: accepts \"1.5\", \"-.5\", \"1e3\"; rejects \"inf\", \"nan\", \"1e99\" (OutOfRange), \"1.5.2\", \"0x10\"; accepted values equal core str::parse"]
fn f32_strict_accepts_clean_rejects_rest() {}

#[test]
#[ignore = "fill 5a: \"1 2 3\" ok; \"1 2\" and \"1 2 3 4\" WrongArity with found; a bad component reports its error"]
fn vec3_strict_needs_exactly_three() {}

#[test]
#[ignore = "fill 5a: non-UTF-8 value: as_str None, bytes intact; eq_ignore_ascii_case(\"FUNC_door\") matches func_door, not ASCII folding of high bytes"]
fn as_str_and_case_insensitive_compare() {}

#[test]
#[ignore = "fill 5a: \"angle\" 90 then \"angles\" \"1 2 3\" gives [1,2,3]; reversed gives [0,90,0]; neither gives zeros; matches oracle_parse_fields"]
fn angles_stock_last_of_angle_or_angles_wins() {}

#[test]
#[ignore = "fill 5a: [0,-1,0] up, [0,-2,0] down; [0,-1,1e-7] and [-0.0,-1,0] (VectorCompare: -0.0 == 0.0 matches) per the oracle"]
fn movedir_special_cases_are_exact() {}

#[test]
#[ignore = "fill 5a: seeded angles: bit-identical to angles_to_axis(angles)[0]; yaw 90 is +y within the leaf bound"]
fn movedir_is_forward_row_elsewhere() {}
