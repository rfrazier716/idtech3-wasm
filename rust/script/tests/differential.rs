//! Differential acceptance shape for the PC parser port.
//!
//! The reference is the C tokenizer (`l_precomp.c` / `l_script.c`) run over
//! the same bytes: token text, type, subtype, numeric values, line, and
//! whitespace flags must match exactly, in order, including warnings.
//! Fixtures here are synthetic and committed; the real-pack corpus
//! (botfiles character/chat/goal/weapon/weight files, UI menu scripts from
//! the harness pack) runs in the slice check, never committed as game data.
//!
//! Expected values are C behavior read from l_script.c/l_precomp.c and
//! cross-checked against the compiled C reference over the same fixtures
//! and the harness-pack scripts (see PR #20 evidence).

use script::{FileLoader, GlobalDefines, Source};

struct NoFiles;
impl FileLoader for NoFiles {
    fn load(&mut self, _filename: &str) -> Option<Vec<u8>> {
        None
    }
}

fn tokens_of(text: &str) -> Vec<script::Token> {
    let globals = GlobalDefines::new();
    let mut source =
        Source::from_memory("fixture", text.as_bytes(), &globals).expect("fixture loads");
    let mut loader = NoFiles;
    let mut out = Vec::new();
    while let Some(token) = source.read_token(&mut loader) {
        out.push(token);
    }
    out
}

#[test]
fn plain_tokens_match_c() {
    let tokens = tokens_of("name \"quoted string\" 42 3.5 { }");
    let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["name", "quoted string", "42", "3.5", "{", "}"]);
}

#[test]
fn defines_expand_like_c() {
    let tokens = tokens_of("#define SKILL 5\nskill SKILL\n");
    let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["skill", "5"]);
}

#[test]
fn conditionals_skip_like_c() {
    let tokens = tokens_of("#ifdef NOPE\nhidden\n#else\nshown\n#endif\n");
    let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["shown"]);
}

fn texts(text: &str) -> Vec<String> {
    tokens_of(text).into_iter().map(|t| t.text).collect()
}

#[test]
fn numbers_match_c_subtypes_and_values() {
    let t = tokens_of("42 0x1F 017 0b101 3.5 .5 10ul 0");
    let got: Vec<(&str, i32, i32)> = t
        .iter()
        .map(|x| (x.text.as_str(), x.subtype, x.int_value))
        .collect();
    assert_eq!(got[0], ("42", 0x1008, 42));
    assert_eq!(got[1], ("0x1F", 0x1100, 31));
    assert_eq!(got[2], ("017", 0x1200, 15));
    assert_eq!(got[3], ("0b101", 0x1400, 5));
    assert_eq!(t[4].subtype, 0x0808);
    assert_eq!(t[4].float_value, 3.5);
    assert_eq!(t[5].float_value, 0.5);
    assert_eq!(got[6].1, 0x1008 | 0x2000 | 0x4000);
    assert_eq!(got[7], ("0", 0x1200, 0)); // leading zero is octal in C
}

#[test]
fn punctuation_longest_match() {
    assert_eq!(
        texts("a>>=2 b... e->f g::h"),
        ["a", ">>=", "2", "b", "...", "e", "->", "f", "g", "::", "h"]
    );
}

#[test]
fn comments_and_lines() {
    let t = tokens_of("one // gone\n/* two\nlines */ three");
    assert_eq!(t.len(), 2);
    assert_eq!(t[1].text, "three");
    assert_eq!(t[1].line, 3);
    assert_eq!(t[1].lines_crossed, 2);
}

#[test]
fn string_escapes_and_concat() {
    assert_eq!(texts(r#""a\nb" "c" "d""#), ["a\nbcd"]); // adjacent strings concatenate
    assert_eq!(texts("'x'"), ["'x'"]); // literal keeps quotes, guest form
}

#[test]
fn macro_params_stringize_merge() {
    let src = "#define CAT(a,b) a##b\n#define STR(x) #x\n#define TWICE(x) x + x\nCAT(hel, lo) STR(hi there) TWICE(3)\n";
    assert_eq!(texts(src), ["hello", "hithere", "3", "+", "3"]); // stringize drops whitespace in C
}

#[test]
fn conditionals_and_if_expr() {
    let src = "#define V 3\n#if V > 2 && defined(V)\nyes\n#elif V == 3\nelif\n#else\nno\n#endif\n#ifndef V\nbad\n#endif\n";
    assert_eq!(texts(src), ["yes", "elif"]); // C #elif ignores prior branch taken
}

#[test]
fn eval_directives() {
    assert_eq!(texts("#eval 2 + 3 * 4\n"), ["14"]);
    assert_eq!(texts("$evalint( 7 - 10 )\n"), ["-", "3"]);
    assert_eq!(texts("#evalfloat 1.5 + 1.25\n"), ["2.75"]);
}

#[test]
fn undef_and_redefine() {
    assert_eq!(
        texts("#define A 1\n#define A 2\nA\n#undef A\nA\n"),
        ["2", "A"]
    );
}

#[test]
fn recursive_define_removed() {
    assert_eq!(texts("#define A A 1\nA\n"), ["1"]);
}

#[test]
fn global_defines_apply() {
    let mut globals = GlobalDefines::new();
    globals.add("SKILL 5").unwrap(); // C grammar NAME value
    globals.add("GREET(x) x").unwrap();
    let mut source = Source::from_memory("f", b"SKILL GREET(hi)", &globals).unwrap();
    let mut loader = NoFiles;
    let mut out = Vec::new();
    while let Some(t) = source.read_token(&mut loader) {
        out.push(t.text);
    }
    assert_eq!(out, ["5", "hi"]);
}

#[test]
fn handle_table_allocation_and_bad_handle() {
    use script::SourceSet;
    struct One;
    impl FileLoader for One {
        fn load(&mut self, _f: &str) -> Option<Vec<u8>> {
            Some(b"x y".to_vec())
        }
    }
    let mut set = SourceSet::new();
    let mut loader = One;
    let h1 = set.load(&mut loader, "a").unwrap();
    let h2 = set.load(&mut loader, "b").unwrap();
    assert_eq!((h1, h2), (1, 2));
    set.free(h1).unwrap();
    assert_eq!(set.load(&mut loader, "c").unwrap(), 1); // first free reused
    assert!(set.free(63).is_err());
    assert!(set.read_token(&mut loader, 0).is_err());
    assert_eq!(set.open_handles(), [1, 2]);
}

#[test]
fn missing_include_warns_and_stops() {
    let globals = GlobalDefines::new();
    let mut source = Source::from_memory("f", b"#include \"nope.h\"\nafter\n", &globals).unwrap();
    let mut loader = NoFiles;
    assert!(source.read_token(&mut loader).is_none());
    let w = source.take_warnings();
    assert!(
        w.iter().any(|x| x.contains("file nope.h not found")),
        "{w:?}"
    );
}

#[test]
fn unterminated_conditional_warns() {
    let globals = GlobalDefines::new();
    let mut source = Source::from_memory("f", b"#ifdef X\nhidden\n", &globals).unwrap();
    let mut loader = NoFiles;
    assert!(source.read_token(&mut loader).is_none());
    assert!(
        source
            .take_warnings()
            .iter()
            .any(|x| x.contains("missing #endif"))
    );
}

#[test]
fn evalfloat_ternary_removes_condition_like_c() {
    // The OA penguin item weights define FLW as 0.0 and expand
    // PS(FLW) through FP(x) = (x < 0 ? 1 : x): the middle
    // $evalfloat is (0.0/20 < 0 ? 1 : 0.0/20). C removes the
    // condition value when it applies `?`, so the false
    // branch divides 0.0 by 20 and the result is 0.00.
    let texts = texts(
        "#define FLW 0.0\n\
         #define FP(x) (x < 0 ? 1 : x)\n\
         #define PS(x) balance($evalfloat(FP(x)), $evalfloat(FP(x/20)), $evalfloat(FP(x*20)))\n\
         PS(FLW)\n",
    );
    assert_eq!(
        texts,
        ["balance", "(", "0.00", ",", "0.00", ",", "0.00", ")"]
    );
}
