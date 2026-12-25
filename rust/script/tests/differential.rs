//! Differential acceptance shape for the PC parser port.
//!
//! The reference is the C tokenizer (`l_precomp.c` / `l_script.c`) run over
//! the same bytes: token text, type, subtype, numeric values, line, and
//! whitespace flags must match exactly, in order, including warnings.
//! Fixtures here are synthetic and committed; the real-pack corpus
//! (botfiles character/chat/goal/weapon/weight files, UI menu scripts from
//! the harness pack) runs in the slice check, never committed as game data.
//!
//! These tests are ignored while the crate is a scaffold. The executor
//! slice that fills the bodies un-ignores them; a body that cannot pass one
//! flags the scaffold defect with evidence instead of weakening the test.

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
#[ignore = "scaffold: executor fills Source bodies, then un-ignore"]
fn plain_tokens_match_c() {
    let tokens = tokens_of("name \"quoted string\" 42 3.5 { }");
    let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["name", "quoted string", "42", "3.5", "{", "}"]);
}

#[test]
#[ignore = "scaffold: executor fills Source bodies, then un-ignore"]
fn defines_expand_like_c() {
    let tokens = tokens_of("#define SKILL 5\nskill SKILL\n");
    let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["skill", "5"]);
}

#[test]
#[ignore = "scaffold: executor fills Source bodies, then un-ignore"]
fn conditionals_skip_like_c() {
    let tokens = tokens_of("#ifdef NOPE\nhidden\n#else\nshown\n#endif\n");
    let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["shown"]);
}
