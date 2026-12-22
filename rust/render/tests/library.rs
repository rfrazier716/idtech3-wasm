//! What a material name means, given the scripts of a pack.

use formats::script::{Tokens, condense};
use render::{MaterialLibrary, ScriptFault, ScriptSet};

fn library(scripts: &[&str]) -> MaterialLibrary {
    let mut set = ScriptSet::default();
    for script in scripts {
        set.add(script.as_bytes()).unwrap();
    }
    set.into_library()
}

fn body(library: &MaterialLibrary, name: &str) -> Option<String> {
    let text = library.find(name.as_bytes())?;
    assert_eq!(text.last(), Some(&0));
    let end = text
        .iter()
        .position(|&byte| byte == b'}')
        .map_or(text.len() - 1, |at| at + 1);
    Some(String::from_utf8(text[..end].to_vec()).unwrap())
}

fn tokens(text: &str) -> Vec<&str> {
    Tokens::new(text.as_bytes())
        .map(|token| std::str::from_utf8(token.text).unwrap())
        .collect()
}

#[test]
fn last_script_wins_but_first_definition_within_it() {
    let library = library(&["a { 1 }\nb { 2 }", "A { 3 }\na { 4 }"]);
    assert_eq!(body(&library, "a").unwrap(), " { 3 }");
    assert_eq!(body(&library, "B").unwrap(), " { 2 }");
    assert_eq!(body(&library, "c"), None);
    assert_eq!(body(&library, ""), None);
}

#[test]
fn broken_scripts_are_refused_with_the_place() {
    let refused = |script: &'static str| ScriptSet::default().add(script.as_bytes()).unwrap_err();
    assert_eq!(
        refused("a { }\n\nb\n\nc {"),
        ScriptFault::NotOpened {
            name: b"b",
            line: 3,
            found: Some((b"c", 5))
        }
    );
    assert_eq!(
        refused("a"),
        ScriptFault::NotOpened {
            name: b"a",
            line: 1,
            found: None
        }
    );
    assert_eq!(
        refused("a \"\" { }"),
        ScriptFault::NotOpened {
            name: b"a",
            line: 1,
            found: None
        }
    );
    assert_eq!(
        refused("/*\n*/ a { { }"),
        ScriptFault::NotClosed {
            name: b"a",
            line: 2
        }
    );
    assert_eq!(
        refused("a { \"b }"),
        ScriptFault::NotClosed {
            name: b"a",
            line: 1
        }
    );
}

#[test]
fn an_empty_name_hides_the_rest() {
    let library = library(&["a { }", "b { }\n\"\"\nc {"]);
    assert!(body(&library, "b").is_some());
    assert!(body(&library, "a").is_none() && body(&library, "c").is_none());
}

#[test]
fn an_open_comment_reaches_into_the_next_script() {
    // "z" comes first in the joined text.
    let library = library(&["a { }\n/* */ b { }", "z { }\n/* open"]);
    assert!(body(&library, "a").is_none());
    assert!(body(&library, "b").is_some() && body(&library, "z").is_some());
}

#[test]
fn quoted_braces_count() {
    let library = library(&["a { \"}\" b { }"]);
    assert!(body(&library, "b").is_some());
}

#[test]
fn tokens_and_condensing_disagree_about_comments() {
    assert_eq!(tokens("a//b /*/ c */ d//\ne"), ["a//b", "d//", "e"]);
    assert_eq!(condense(b"a//b\n  c /*/ d */ e/**/f"), b"a\nc d */ ef");
    assert_eq!(condense(b"\r\n a \t \"x  // y\" \n"), b"\na \"x  // y\"");
}
