//! The hand-written JSON reader: RFC 8259, bounded, offset errors.

use map_scripting::json::{JsonErrorKind, JsonLimits, JsonValue, parse};

fn err(input: &[u8]) -> (JsonErrorKind, usize) {
    let e = parse(input, JsonLimits::DEFAULT).unwrap_err();
    (e.kind, e.offset)
}

#[test]
fn parses_rfc8259_values_with_offsets() {
    let doc = parse(
        br#"{"a":[1,-2.5e2,true,false,null,"x"],"b":{}}"#,
        JsonLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(doc.offset, 0);
    let a = doc.get("a").unwrap();
    assert_eq!(a.offset, 5);
    let items = a.as_array().unwrap();
    assert_eq!(items.len(), 6);
    assert_eq!(items[0].offset, 6);
    assert_eq!(items[0].as_i32(), Some(1));
    assert_eq!(items[1].as_f32(), Some(-250.0));
    assert_eq!(items[2].as_bool(), Some(true));
    assert_eq!(items[3].as_bool(), Some(false));
    assert!(matches!(items[4].value, JsonValue::Null));
    assert_eq!(items[5].as_str().unwrap().text(), "x");
    assert!(matches!(doc.get("b").unwrap().value, JsonValue::Object(_)));
    assert_eq!(doc.get("missing"), None);
    // Scalars at the root, whitespace around them.
    assert_eq!(
        parse(b" 42 ", JsonLimits::DEFAULT).unwrap().as_i32(),
        Some(42)
    );
    assert_eq!(
        parse(b"\"s\"", JsonLimits::DEFAULT)
            .unwrap()
            .as_str()
            .unwrap()
            .text(),
        "s"
    );
}

#[test]
fn string_escapes_and_surrogate_pairs() {
    let doc = parse(br#""a\nb\"\\\/\b\f\r\tA\ud83d\ude00""#, JsonLimits::DEFAULT).unwrap();
    assert_eq!(
        doc.as_str().unwrap().text(),
        "a\nb\"\\/\u{8}\u{c}\r\tA\u{1f600}"
    );
    // Lone surrogates are BadEscape at the escape's backslash.
    assert_eq!(err(br#""\ud800""#), (JsonErrorKind::BadEscape, 1));
    assert_eq!(err(br#""\udc00""#), (JsonErrorKind::BadEscape, 1));
    assert_eq!(err(br#""\ud800A""#), (JsonErrorKind::BadEscape, 1));
    assert_eq!(err(br#""\ud800\ud800""#), (JsonErrorKind::BadEscape, 1));
    assert_eq!(err(br#""\x""#), (JsonErrorKind::BadEscape, 2));
    assert_eq!(err(br#""\u00g0""#), (JsonErrorKind::BadEscape, 5));
}

#[test]
fn rejects_non_json_with_offsets() {
    // Trailing comma: the closing bracket where a value was expected.
    assert_eq!(err(b"[1,]"), (JsonErrorKind::UnexpectedByte, 3));
    assert_eq!(err(br#"{"a":1,}"#), (JsonErrorKind::UnexpectedByte, 7));
    // Comments are not JSON.
    assert_eq!(err(b"[1] // hi"), (JsonErrorKind::TrailingData, 4));
    assert_eq!(err(b"/*x*/1"), (JsonErrorKind::UnexpectedByte, 0));
    // Leading zeros, bare signs, NaN, single quotes.
    assert_eq!(err(b"01"), (JsonErrorKind::BadNumber, 1));
    assert_eq!(err(b"+1"), (JsonErrorKind::UnexpectedByte, 0));
    assert_eq!(err(b".5"), (JsonErrorKind::UnexpectedByte, 0));
    assert_eq!(err(b"NaN"), (JsonErrorKind::UnexpectedByte, 0));
    assert_eq!(err(b"'x'"), (JsonErrorKind::UnexpectedByte, 0));
    assert_eq!(err(b"1."), (JsonErrorKind::BadNumber, 2));
    assert_eq!(err(b"1e"), (JsonErrorKind::BadNumber, 2));
    assert_eq!(err(b"-"), (JsonErrorKind::BadNumber, 1));
    assert_eq!(err(b""), (JsonErrorKind::UnexpectedEnd, 0));
    assert_eq!(err(b"tru"), (JsonErrorKind::UnexpectedEnd, 3));
    assert_eq!(err(b"trux"), (JsonErrorKind::UnexpectedByte, 3));
    assert_eq!(err(b"[1 2]"), (JsonErrorKind::UnexpectedByte, 3));
    assert_eq!(err(b"[1}"), (JsonErrorKind::UnexpectedByte, 2));
    // Unescaped control byte in a string.
    assert_eq!(err(b"\"a\x01b\""), (JsonErrorKind::UnexpectedByte, 2));
}

#[test]
fn duplicate_object_keys_refused() {
    assert_eq!(err(br#"{"a":1,"a":2}"#), (JsonErrorKind::DuplicateKey, 7));
    // Decoded equality: "a" and "\u0061" are the same key.
    assert_eq!(
        err(br#"{"a":1,"\u0061":2}"#),
        (JsonErrorKind::DuplicateKey, 7)
    );
    // The same key in different objects is fine.
    assert!(parse(br#"[{"a":1},{"a":2}]"#, JsonLimits::DEFAULT).is_ok());
}

#[test]
fn invalid_utf8_refused() {
    assert_eq!(err(b"\"\xff\""), (JsonErrorKind::BadUtf8, 1));
    assert_eq!(err(b"\"\xc0\x80\""), (JsonErrorKind::BadUtf8, 1)); // overlong
    assert_eq!(err(b"\"\xed\xa0\x80\""), (JsonErrorKind::BadUtf8, 1)); // surrogate
    assert_eq!(err(b"\"\xf4\x90\x80\x80\""), (JsonErrorKind::BadUtf8, 1)); // > U+10FFFF
    assert_eq!(err(b"\"\xe2\x82\""), (JsonErrorKind::BadUtf8, 1)); // truncated
    // Valid multibyte passes through borrowed.
    let doc = parse("\"caf\u{e9} \u{1f600}\"".as_bytes(), JsonLimits::DEFAULT).unwrap();
    assert_eq!(doc.as_str().unwrap().text(), "caf\u{e9} \u{1f600}");
}

#[test]
fn depth_value_and_size_limits_hold() {
    // 100k nested brackets: TooDeep, no stack overflow.
    let deep = vec![b'['; 100_000];
    assert_eq!(
        parse(&deep, JsonLimits::DEFAULT).unwrap_err().kind,
        JsonErrorKind::TooDeep
    );
    let limits = JsonLimits {
        max_depth: 3,
        max_values: 5,
        max_bytes: 64,
    };
    assert!(parse(b"[[[1]]]", limits).is_ok());
    assert_eq!(
        parse(b"[[[[1]]]]", limits).unwrap_err().kind,
        JsonErrorKind::TooDeep
    );
    assert_eq!(
        parse(b"[1,2,3,4,5]", limits).unwrap_err().kind,
        JsonErrorKind::TooManyValues
    );
    let long = vec![b' '; 65];
    let e = parse(&long, limits).unwrap_err();
    assert_eq!((e.kind, e.offset), (JsonErrorKind::TooLong, 64));
}

#[test]
fn numeric_conversions_are_exact() {
    let i32_of = |s: &[u8]| parse(s, JsonLimits::DEFAULT).unwrap().as_i32();
    assert_eq!(i32_of(b"2147483647"), Some(i32::MAX));
    assert_eq!(i32_of(b"-2147483648"), Some(i32::MIN));
    assert_eq!(i32_of(b"2147483648"), None);
    assert_eq!(i32_of(b"2.0"), None);
    assert_eq!(i32_of(b"1e3"), None);
    assert_eq!(i32_of(b"-0"), Some(0));
    let f32_of = |s: &[u8]| parse(s, JsonLimits::DEFAULT).unwrap().as_f32();
    assert_eq!(f32_of(b"2"), Some(2.0));
    assert_eq!(f32_of(b"0.1"), Some(0.1f32));
    assert_eq!(f32_of(b"1e39"), None); // would be infinite
    assert_eq!(f32_of(b"1e-50"), Some(0.0)); // underflow is finite
    assert_eq!(f32_of(b"-0").unwrap().to_bits(), (-0.0f32).to_bits());
    assert_eq!(f32_of(b"\"2\""), None);
}

#[test]
fn seeded_mutations_never_panic() {
    // 10k seeded single-byte mutations of a valid document: parse
    // either succeeds or reports, never panics.
    let base = br#"{"format":1,"registers":[{"name":"stage","kind":"int","min":0,"max":3}],"sequences":[{"name":"s","steps":[{"call":"announce","args":{"msg":"hi","team":"red"}},{"wait_range":[100,300]},{"guard":{"reg":"stage","ge":1},"else":"abort"}]}]}"#;
    let mut state: u32 = 0x1234_5678;
    let mut next = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 16
    };
    for _ in 0..10_000 {
        let mut doc = base.to_vec();
        let at = (next() as usize) % doc.len();
        doc[at] = (next() % 256) as u8;
        let _ = parse(&doc, JsonLimits::DEFAULT);
    }
}

#[test]
fn many_key_object_is_not_quadratic() {
    // Regression: the duplicate-key check once compared each key
    // against every earlier key, so a 32,000-key object inside the
    // default limits took tens of seconds. The set-based check
    // parses the same shape in well under the bound even in a
    // debug build, and a duplicate at the very end still reports
    // its own offset.
    let mut doc = String::from("{");
    for i in 0..32_000 {
        if i > 0 {
            doc.push(',');
        }
        doc.push_str(&format!("\"k{i}\":{i}"));
    }
    let start = std::time::Instant::now();
    let parsed = parse(doc.as_bytes(), JsonLimits::DEFAULT);
    assert!(parsed.is_err(), "unterminated object is still refused");
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "32k-key object took {:?}",
        start.elapsed()
    );
    let mut closed = doc.clone();
    closed.push('}');
    let start = std::time::Instant::now();
    assert!(parse(closed.as_bytes(), JsonLimits::DEFAULT).is_ok());
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    let dup_offset = doc.len() + 1;
    let dup = format!("{doc},\"k0\":0}}");
    assert_eq!(
        err(dup.as_bytes()),
        (JsonErrorKind::DuplicateKey, dup_offset)
    );
    // Escaped keys decode before comparison, at scale too.
    let mut escaped = String::from("{");
    for i in 0..16_000 {
        if i > 0 {
            escaped.push(',');
        }
        escaped.push_str(&format!("\"\\u006b{i}\":{i}"));
    }
    escaped.push('}');
    let start = std::time::Instant::now();
    assert!(parse(escaped.as_bytes(), JsonLimits::DEFAULT).is_ok());
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}
