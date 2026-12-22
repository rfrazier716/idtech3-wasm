//! Words and numbers of scripts.
use formats::script::{Tokens, number};

#[test]
fn numbers_are_those_of_atof() {
    for (word, value) in [
        ("12", 12.0),
        ("-.5", -0.5),
        ("+5.", 5.0),
        (" \t7", 7.0),
        ("1.5.2", 1.5),
        ("3x", 3.0),
        ("1e3", 1000.0),
        ("1e", 1.0),
        ("1e+", 1.0),
        ("2E-1x", 0.2),
        ("1e999", f64::INFINITY),
        ("-infinite", f64::NEG_INFINITY),
        ("0x1F", 31.0),
        ("-0X.8", -0.5),
        ("0x1p-3", 0.125),
        ("0x1.8P+1", 3.0),
        ("0x1pz", 1.0),
    ] {
        assert_eq!(number(word.as_bytes()), value, "{word}");
    }
    for none in ["", "-", "+", ".", "-.", "x1", "e5", "0x", "(", "i"] {
        assert_eq!(number(none.as_bytes()), 0.0, "{none}");
    }
    assert!(number(b"nano").is_nan());
    assert!(number(b"-0").is_sign_negative());
    // More digits than fit
    assert_eq!(number(b"0x10000000000000000000"), 2_f64.powi(76));
    assert_eq!(number(b"0x0.00000000000000000001"), 2_f64.powi(-80));
}

#[test]
fn a_line_ends_at_the_first_word_of_the_next() {
    let mut tokens = Tokens::new(b"a /* \n */ b // c\n\n d e\nf \"\" g");
    let word = |tokens: &mut Tokens<'static>| tokens.next_on_line().map(|token| token.text);
    assert_eq!(word(&mut tokens), Some(&b"a"[..]));
    // A line break inside a comment does not count
    assert_eq!(word(&mut tokens), Some(&b"b"[..]));
    assert_eq!(word(&mut tokens), None);
    // Now in the next line, which can be skipped from here
    assert_eq!(word(&mut tokens), Some(&b"d"[..]));
    tokens.skip_line();
    assert_eq!(word(&mut tokens), Some(&b"f"[..]));
    assert_eq!(word(&mut tokens), Some(&b""[..]));
    tokens.skip_line();
    assert_eq!(word(&mut tokens), None);
    tokens.skip_line();
}
