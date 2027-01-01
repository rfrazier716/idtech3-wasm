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

mod common;

use world_entities::{
    FieldError, FieldValue, angles_stock, movedir_from_angles, parse_entity_lump,
};

// ---------------------------------------------------------------------
// Oracles, transcribed from bg_lib.c. `string` is a byte slice read as
// a C string: at or past the end, or at a NUL, reads 0. `double` is
// f32 throughout, as q3lcc compiles it.
// ---------------------------------------------------------------------

fn byte(s: &[u8], at: usize) -> u8 {
    s.get(at).copied().unwrap_or(0)
}

fn oracle_atoi(string: &[u8]) -> i32 {
    let mut string = string;
    while (byte(string, 0) as i8) <= b' ' as i8 {
        if byte(string, 0) == 0 {
            return 0;
        }
        string = &string[1..];
    }
    let sign;
    match byte(string, 0) {
        b'+' => {
            string = &string[1..];
            sign = 1;
        }
        b'-' => {
            string = &string[1..];
            sign = -1;
        }
        _ => sign = 1,
    }
    let mut value: i32 = 0;
    loop {
        let c = byte(string, 0);
        if c != 0 {
            string = &string[1..];
        }
        if !c.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add((c - b'0') as i32);
    }
    value.wrapping_mul(sign)
}

fn oracle_atof(string: &[u8]) -> f32 {
    let mut string = string;
    while (byte(string, 0) as i8) <= b' ' as i8 {
        if byte(string, 0) == 0 {
            return 0.0;
        }
        string = &string[1..];
    }
    let sign: f32;
    match byte(string, 0) {
        b'+' => {
            string = &string[1..];
            sign = 1.0;
        }
        b'-' => {
            string = &string[1..];
            sign = -1.0;
        }
        _ => sign = 1.0,
    }
    let mut value: f32 = 0.0;
    let mut c = byte(string, 0);
    if c != b'.' {
        loop {
            c = byte(string, 0);
            if c != 0 {
                string = &string[1..];
            }
            if !c.is_ascii_digit() {
                break;
            }
            value = value * 10.0 + (c - b'0') as f32;
        }
    } else {
        string = &string[1..];
    }
    if c == b'.' {
        let mut fraction: f32 = 0.1;
        loop {
            c = byte(string, 0);
            if c != 0 {
                string = &string[1..];
            }
            if !c.is_ascii_digit() {
                break;
            }
            value += (c - b'0') as f32 * fraction;
            fraction *= 0.1;
        }
    }
    value * sign
}

fn oracle_underscore_atof(string_ptr: &mut &[u8]) -> f32 {
    let mut string = *string_ptr;
    while (byte(string, 0) as i8) <= b' ' as i8 {
        if byte(string, 0) == 0 {
            *string_ptr = string;
            return 0.0;
        }
        string = &string[1..];
    }
    let sign: f32;
    match byte(string, 0) {
        b'+' => {
            string = &string[1..];
            sign = 1.0;
        }
        b'-' => {
            string = &string[1..];
            sign = -1.0;
        }
        _ => sign = 1.0,
    }
    let mut value: f32 = 0.0;
    let mut c: u8 = b'0';
    if byte(string, 0) != b'.' {
        loop {
            c = byte(string, 0);
            if c != 0 {
                string = &string[1..];
            }
            if !c.is_ascii_digit() {
                break;
            }
            value = value * 10.0 + (c - b'0') as f32;
        }
    }
    if c == b'.' {
        let mut fraction: f32 = 0.1;
        loop {
            c = byte(string, 0);
            if c != 0 {
                string = &string[1..];
            }
            if !c.is_ascii_digit() {
                break;
            }
            value += (c - b'0') as f32 * fraction;
            fraction *= 0.1;
        }
    }
    *string_ptr = string;
    value * sign
}

/// sscanf(buffer, "%f %f %f"): the format walk assigns all three.
/// Adaptation, matching the crate: a read at the end yields 0 and
/// does not advance, where stock `_atof` steps past the NUL into the
/// following spawn string (see the crate's Cursor docs).
fn oracle_sscanf_vec3(buffer: &[u8]) -> [f32; 3] {
    let mut buffer = buffer;
    [
        oracle_underscore_atof(&mut buffer),
        oracle_underscore_atof(&mut buffer),
        oracle_underscore_atof(&mut buffer),
    ]
}

fn oracle_parse_fields(pairs: &[(&[u8], &[u8])]) -> [f32; 3] {
    let mut angles = [0.0; 3];
    for (key, value) in pairs {
        if key.eq_ignore_ascii_case(b"angles") {
            angles = oracle_sscanf_vec3(value);
        } else if key.eq_ignore_ascii_case(b"angle") {
            let v = oracle_atof(value);
            angles[0] = 0.0;
            angles[1] = v;
            angles[2] = 0.0;
        }
    }
    angles
}

fn oracle_set_movedir(angles: [f32; 3]) -> [f32; 3] {
    // VectorCompare is exact == per lane.
    if angles == [0.0, -1.0, 0.0] {
        [0.0, 0.0, 1.0]
    } else if angles == [0.0, -2.0, 0.0] {
        [0.0, 0.0, -1.0]
    } else {
        deterministic_math::angles_to_axis(angles)[0]
    }
}

fn bits(v: [f32; 3]) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}

#[test]
fn i32_stock_matches_bg_lib_atoi() {
    for s in [
        b"".as_slice(),
        b" 42",
        b"+7",
        b"-13x",
        b"abc",
        b"\x80 5",
        b"2147483648",
        b"99999999999",
        b"1e3",
        b"-2147483648",
        b"  - 5",
        b"\xff\xfe9",
        b"00012",
        b"+",
        b"-",
        b"3.9",
    ] {
        assert_eq!(FieldValue(s).i32_stock(), oracle_atoi(s), "{s:?}");
    }
    assert_eq!(FieldValue(b"2147483648").i32_stock(), i32::MIN);
    assert_eq!(FieldValue(b"1e3").i32_stock(), 1);
    let mut state = 0xa701_u64;
    for _ in 0..20_000 {
        let len = (common::lcg(&mut state) % 16) as usize;
        let s: Vec<u8> = (0..len)
            .map(|_| b" +-0123456789abex\x80"[(common::lcg(&mut state) as usize) % 18])
            .collect();
        assert_eq!(FieldValue(&s).i32_stock(), oracle_atoi(&s), "{s:?}");
    }
}

#[test]
fn f32_stock_matches_bg_lib_atof_bits() {
    for s in [
        b"".as_slice(),
        b".5",
        b"1e3",
        b"inf",
        b"-0",
        b"  -12.25xyz",
        b"5.",
        b".",
        b"-.",
        b"0.1",
        b"123456789.987654321",
        b"\x80\xff2.5",
        b"999999999999999999999999999999999999999999",
        b"0.00000000000000000000000000000000000000001",
    ] {
        assert_eq!(
            FieldValue(s).f32_stock().to_bits(),
            oracle_atof(s).to_bits(),
            "{s:?}"
        );
    }
    assert_eq!(FieldValue(b".5").f32_stock(), 0.5);
    assert_eq!(FieldValue(b"1e3").f32_stock(), 1.0);
    assert_eq!(FieldValue(b"inf").f32_stock(), 0.0);
    assert_eq!(FieldValue(b"-0").f32_stock().to_bits(), (-0.0f32).to_bits());
    let mut state = 0xa70f_u64;
    for _ in 0..50_000 {
        let mut s = Vec::new();
        if common::lcg(&mut state).is_multiple_of(3) {
            s.push(b" +-"[(common::lcg(&mut state) as usize) % 3]);
        }
        for _ in 0..common::lcg(&mut state) % 12 {
            s.push(b'0' + (common::lcg(&mut state) % 10) as u8);
        }
        if common::lcg(&mut state).is_multiple_of(2) {
            s.push(b'.');
            for _ in 0..common::lcg(&mut state) % 12 {
                s.push(b'0' + (common::lcg(&mut state) % 10) as u8);
            }
        }
        assert_eq!(
            FieldValue(&s).f32_stock().to_bits(),
            oracle_atof(&s).to_bits(),
            "{s:?}"
        );
    }
}

#[test]
fn vec3_stock_matches_bg_lib_sscanf_bits() {
    for s in [
        b"1 2 3".as_slice(),
        b"1 2",
        b"",
        b".5 1 2",
        b"1,2,3",
        b"1\t2\n3",
        b"1 2 3 4",
        b"-1.5 +2.25 3.",
        b"  7   8   9  ",
        b"a b c",
        b"1 a 3",
        b"-.5 1 2",
        b"1.5.5 2 3",
    ] {
        assert_eq!(
            bits(FieldValue(s).vec3_stock()),
            bits(oracle_sscanf_vec3(s)),
            "{s:?}"
        );
    }
    assert_eq!(FieldValue(b"1 2").vec3_stock(), [1.0, 2.0, 0.0]);
    assert_eq!(FieldValue(b".5 1 2").vec3_stock(), [0.0, 0.0, 0.0]);
    assert_eq!(FieldValue(b"1,2,3").vec3_stock(), [1.0, 2.0, 3.0]);
    let mut state = 0x55ca_u64;
    for _ in 0..20_000 {
        let len = (common::lcg(&mut state) % 24) as usize;
        let s: Vec<u8> = (0..len)
            .map(|_| b" +-0123456789.,ex\t"[(common::lcg(&mut state) as usize) % 18])
            .collect();
        assert_eq!(
            bits(FieldValue(&s).vec3_stock()),
            bits(oracle_sscanf_vec3(&s)),
            "{s:?}"
        );
    }
}

#[test]
fn spawnflags_stock_is_atoi_bits() {
    assert_eq!(FieldValue(b"-1").spawnflags_stock(), u32::MAX);
    assert_eq!(FieldValue(b"4").spawnflags_stock(), 4);
    assert_eq!(FieldValue(b"x").spawnflags_stock(), 0);
}

#[test]
fn i32_strict_accepts_clean_rejects_rest() {
    assert_eq!(FieldValue(b" -12 ").i32_strict(), Ok(-12));
    assert_eq!(FieldValue(b"+0").i32_strict(), Ok(0));
    assert_eq!(FieldValue(b"2147483647").i32_strict(), Ok(i32::MAX));
    assert_eq!(FieldValue(b"-2147483648").i32_strict(), Ok(i32::MIN));
    assert_eq!(FieldValue(b"").i32_strict(), Err(FieldError::Empty));
    assert_eq!(FieldValue(b"  ").i32_strict(), Err(FieldError::Empty));
    assert_eq!(
        FieldValue(b"12x").i32_strict(),
        Err(FieldError::Unexpected { at: 2 })
    );
    assert_eq!(
        FieldValue(b" 12x").i32_strict(),
        Err(FieldError::Unexpected { at: 3 })
    );
    assert_eq!(
        FieldValue(b"2147483648").i32_strict(),
        Err(FieldError::OutOfRange)
    );
    assert_eq!(
        FieldValue(b"1.0").i32_strict(),
        Err(FieldError::Unexpected { at: 1 })
    );
    assert!(FieldValue(b"--1").i32_strict().is_err());
    assert!(FieldValue(b"1 2").i32_strict().is_err());
}

#[test]
fn f32_strict_accepts_clean_rejects_rest() {
    for s in [b"1.5".as_slice(), b"-.5", b"1e3", b" +2.5e-2 ", b"5.", b"0"] {
        let got = FieldValue(s).f32_strict().unwrap();
        let want: f32 = core::str::from_utf8(s).unwrap().trim().parse().unwrap();
        assert_eq!(got.to_bits(), want.to_bits(), "{s:?}");
    }
    assert!(FieldValue(b"inf").f32_strict().is_err());
    assert!(FieldValue(b"nan").f32_strict().is_err());
    assert_eq!(
        FieldValue(b"1e99").f32_strict(),
        Err(FieldError::OutOfRange)
    );
    assert_eq!(
        FieldValue(b"1.5.2").f32_strict(),
        Err(FieldError::Unexpected { at: 3 })
    );
    assert_eq!(
        FieldValue(b"0x10").f32_strict(),
        Err(FieldError::Unexpected { at: 1 })
    );
    assert_eq!(FieldValue(b"").f32_strict(), Err(FieldError::Empty));
    assert!(FieldValue(b".").f32_strict().is_err());
    assert!(FieldValue(b"1e").f32_strict().is_err());
    assert!(FieldValue(b"1_000").f32_strict().is_err());
}

#[test]
fn vec3_strict_needs_exactly_three() {
    assert_eq!(
        FieldValue(b"1 2.5 -3e2").vec3_strict(),
        Ok([1.0, 2.5, -300.0])
    );
    assert_eq!(
        FieldValue(b"1 2").vec3_strict(),
        Err(FieldError::WrongArity { found: 2 })
    );
    assert_eq!(
        FieldValue(b"1 2 3 4").vec3_strict(),
        Err(FieldError::WrongArity { found: 4 })
    );
    assert_eq!(
        FieldValue(b"").vec3_strict(),
        Err(FieldError::WrongArity { found: 0 })
    );
    assert_eq!(
        FieldValue(b"1 x 3").vec3_strict(),
        Err(FieldError::Unexpected { at: 2 })
    );
}

#[test]
fn as_str_and_case_insensitive_compare() {
    let v = FieldValue(b"func_door\xff");
    assert_eq!(v.as_str(), None);
    assert_eq!(v.as_bytes(), b"func_door\xff");
    assert!(FieldValue(b"func_door").eq_ignore_ascii_case("FUNC_door"));
    assert!(!FieldValue(b"func_door").eq_ignore_ascii_case("func_doo"));
    assert!(!FieldValue(&[0xff]).eq_ignore_ascii_case("\u{ff}"));
    assert!(FieldValue(&[0xff]).as_str().is_none());
}

#[test]
fn angles_stock_last_of_angle_or_angles_wins() {
    for lump in [
        b"{ \"angle\" \"90\" \"angles\" \"1 2 3\" }".as_slice(),
        b"{ \"angles\" \"1 2 3\" \"angle\" \"90\" }".as_slice(),
        b"{ \"classname\" \"x\" }".as_slice(),
        b"{ \"ANGLE\" \"-1\" }".as_slice(),
        b"{ \"angles\" \".5 1 2\" }".as_slice(),
    ] {
        let record = parse_entity_lump(lump).next().unwrap().unwrap();
        let pairs: Vec<(&[u8], &[u8])> = record.pairs().map(|(k, v)| (k, v.as_bytes())).collect();
        assert_eq!(
            bits(angles_stock(&record)),
            bits(oracle_parse_fields(&pairs)),
            "{lump:?}"
        );
    }
    let record = parse_entity_lump(b"{ \"angle\" \"90\" \"angles\" \"1 2 3\" }")
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(angles_stock(&record), [1.0, 2.0, 3.0]);
    let record = parse_entity_lump(b"{ \"angles\" \"1 2 3\" \"angle\" \"90\" }")
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(angles_stock(&record), [0.0, 90.0, 0.0]);
}

#[test]
fn movedir_special_cases_are_exact() {
    for angles in [
        [0.0, -1.0, 0.0],
        [0.0, -2.0, 0.0],
        [0.0, -1.0, 1e-7],
        [-0.0, -1.0, 0.0],
        [0.0, -1.0000001, 0.0],
        [f32::NAN, -1.0, 0.0],
    ] {
        assert_eq!(
            bits(movedir_from_angles(angles)),
            bits(oracle_set_movedir(angles)),
            "{angles:?}"
        );
    }
    assert_eq!(movedir_from_angles([0.0, -1.0, 0.0]), [0.0, 0.0, 1.0]);
    assert_eq!(movedir_from_angles([0.0, -2.0, 0.0]), [0.0, 0.0, -1.0]);
    // -0.0 == 0.0 under VectorCompare, so this is still straight up.
    assert_eq!(movedir_from_angles([-0.0, -1.0, 0.0]), [0.0, 0.0, 1.0]);
}

#[test]
fn movedir_is_forward_row_elsewhere() {
    let mut state = 0xaced_u64;
    for _ in 0..10_000 {
        let angles = [
            (common::lcg(&mut state) % 72000) as f32 / 100.0 - 360.0,
            (common::lcg(&mut state) % 72000) as f32 / 100.0 - 360.0,
            (common::lcg(&mut state) % 72000) as f32 / 100.0 - 360.0,
        ];
        assert_eq!(
            bits(movedir_from_angles(angles)),
            bits(deterministic_math::angles_to_axis(angles)[0])
        );
    }
    let up = movedir_from_angles([0.0, 90.0, 0.0]);
    assert!(up[0].abs() < 1e-6 && (up[1] - 1.0).abs() < 1e-6 && up[2] == 0.0);
}
