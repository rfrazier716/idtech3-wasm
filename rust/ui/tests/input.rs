//! Stock key decoding.
//!
//! Oracle: the numbering is read at test time from
//! `engine/code/client/keycodes.h` (the `keyNum_t` enum and
//! `K_CHAR_FLAG`), so the table in `input.rs` is checked against the C
//! header, not against itself; the activate sets are from
//! `Menu_DefaultKey` in `engine/code/q3_ui/ui_qmenu.c`.

mod common;

use std::collections::HashMap;

use ui::{KeyEvent, Nav, PointerButton, UiInput, decode_stock};

/// Parses the keyNum_t enum out of keycodes.h: name -> number.
fn keycodes() -> HashMap<String, i32> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../engine/code/client/keycodes.h"
    );
    let text = std::fs::read_to_string(path).expect("keycodes.h");
    let body = text
        .split("typedef enum {")
        .nth(1)
        .unwrap()
        .split("} keyNum_t")
        .next()
        .unwrap();
    let mut map = HashMap::new();
    let mut value = 0i32;
    for line in body.lines() {
        let line = line.split("//").next().unwrap().split("/*").next().unwrap();
        let line = line.trim().trim_end_matches(',');
        if line.is_empty() {
            continue;
        }
        let (name, explicit) = match line.split_once('=') {
            Some((name, v)) => (name.trim(), Some(v.trim().parse::<i32>().unwrap())),
            None => (line, None),
        };
        if let Some(v) = explicit {
            value = v;
        }
        map.insert(name.to_string(), value);
        value += 1;
    }
    map
}

fn decode(key: i32) -> Option<UiInput> {
    decode_stock(KeyEvent {
        key,
        down: true,
        time_ms: 0,
    })
}

#[test]
fn numbering_matches_keycodes_h() {
    let keys = keycodes();
    let named: &[(&str, UiInput)] = &[
        ("K_TAB", UiInput::Nav(Nav::Next)),
        ("K_ENTER", UiInput::Nav(Nav::Accept)),
        ("K_ESCAPE", UiInput::Nav(Nav::Cancel)),
        ("K_BACKSPACE", UiInput::Nav(Nav::Backspace)),
        ("K_UPARROW", UiInput::Nav(Nav::Up)),
        ("K_DOWNARROW", UiInput::Nav(Nav::Down)),
        ("K_LEFTARROW", UiInput::Nav(Nav::Left)),
        ("K_RIGHTARROW", UiInput::Nav(Nav::Right)),
        ("K_INS", UiInput::Nav(Nav::Insert)),
        ("K_DEL", UiInput::Nav(Nav::Delete)),
        ("K_PGDN", UiInput::Nav(Nav::PageDown)),
        ("K_PGUP", UiInput::Nav(Nav::PageUp)),
        ("K_HOME", UiInput::Nav(Nav::Home)),
        ("K_END", UiInput::Nav(Nav::End)),
        ("K_KP_HOME", UiInput::Nav(Nav::Home)),
        ("K_KP_UPARROW", UiInput::Nav(Nav::Up)),
        ("K_KP_PGUP", UiInput::Nav(Nav::PageUp)),
        ("K_KP_LEFTARROW", UiInput::Nav(Nav::Left)),
        ("K_KP_RIGHTARROW", UiInput::Nav(Nav::Right)),
        ("K_KP_END", UiInput::Nav(Nav::End)),
        ("K_KP_DOWNARROW", UiInput::Nav(Nav::Down)),
        ("K_KP_PGDN", UiInput::Nav(Nav::PageDown)),
        ("K_KP_ENTER", UiInput::Nav(Nav::Accept)),
        ("K_KP_INS", UiInput::Nav(Nav::Insert)),
        ("K_KP_DEL", UiInput::Nav(Nav::Delete)),
        ("K_MOUSE1", UiInput::Press(PointerButton::Primary)),
        ("K_MOUSE2", UiInput::Press(PointerButton::Secondary)),
        ("K_MOUSE3", UiInput::Press(PointerButton::Middle)),
        ("K_MWHEELDOWN", UiInput::Wheel(-1)),
        ("K_MWHEELUP", UiInput::Wheel(1)),
    ];
    for (name, expect) in named {
        let number = keys[*name];
        assert_eq!(decode(number), Some(*expect), "{name} = {number}");
    }
    for i in 1..=4 {
        let name = format!("K_JOY{i}");
        assert_eq!(
            decode(keys[&name]),
            Some(UiInput::Nav(Nav::Accept)),
            "{name}"
        );
    }
    for i in 1..=16 {
        let name = format!("K_AUX{i}");
        assert_eq!(
            decode(keys[&name]),
            Some(UiInput::Nav(Nav::Accept)),
            "{name}"
        );
    }
}

#[test]
fn char_flag_decodes_to_char() {
    for ch in 0..=255u8 {
        assert_eq!(decode(ch as i32 | 1024), Some(UiInput::Char(ch)), "{ch}");
    }
    assert_eq!(decode(8 | 1024), Some(UiInput::Char(8)), "ctrl-h");
}

#[test]
fn releases_are_none() {
    for key in -5..600 {
        assert_eq!(
            decode_stock(KeyEvent {
                key,
                down: false,
                time_ms: 0
            }),
            None,
            "{key}"
        );
    }
}

#[test]
fn navigation_and_keypad_twins() {
    let keys = keycodes();
    for (a, b) in [
        ("K_UPARROW", "K_KP_UPARROW"),
        ("K_DOWNARROW", "K_KP_DOWNARROW"),
        ("K_LEFTARROW", "K_KP_LEFTARROW"),
        ("K_RIGHTARROW", "K_KP_RIGHTARROW"),
        ("K_HOME", "K_KP_HOME"),
        ("K_END", "K_KP_END"),
        ("K_PGUP", "K_KP_PGUP"),
        ("K_PGDN", "K_KP_PGDN"),
        ("K_INS", "K_KP_INS"),
        ("K_DEL", "K_KP_DEL"),
        ("K_ENTER", "K_KP_ENTER"),
    ] {
        assert_eq!(decode(keys[a]), decode(keys[b]), "{a} vs {b}");
        assert!(decode(keys[a]).is_some());
    }
}

#[test]
fn activate_set_matches_menu_default_key() {
    let keys = keycodes();
    // Menu_DefaultKey activate arms: K_JOY1..4, K_AUX1..16, K_KP_ENTER, K_ENTER.
    for name in ["K_ENTER", "K_KP_ENTER"] {
        assert_eq!(decode(keys[name]), Some(UiInput::Nav(Nav::Accept)));
    }
    for i in 1..=4 {
        assert_eq!(
            decode(keys[&format!("K_JOY{i}")]),
            Some(UiInput::Nav(Nav::Accept))
        );
    }
    for i in 1..=16 {
        assert_eq!(
            decode(keys[&format!("K_AUX{i}")]),
            Some(UiInput::Nav(Nav::Accept))
        );
    }
    assert_eq!(decode(keys["K_ESCAPE"]), Some(UiInput::Nav(Nav::Cancel)));
    assert_eq!(decode(keys["K_TAB"]), Some(UiInput::Nav(Nav::Next)));
    assert_eq!(
        decode(keys["K_BACKSPACE"]),
        Some(UiInput::Nav(Nav::Backspace))
    );
}

#[test]
fn mouse_and_wheel() {
    let keys = keycodes();
    assert_eq!(
        decode(keys["K_MOUSE1"]),
        Some(UiInput::Press(PointerButton::Primary))
    );
    assert_eq!(
        decode(keys["K_MOUSE2"]),
        Some(UiInput::Press(PointerButton::Secondary))
    );
    assert_eq!(
        decode(keys["K_MOUSE3"]),
        Some(UiInput::Press(PointerButton::Middle))
    );
    assert_eq!(decode(keys["K_MWHEELUP"]), Some(UiInput::Wheel(1)));
    assert_eq!(decode(keys["K_MWHEELDOWN"]), Some(UiInput::Wheel(-1)));
}

#[test]
fn printable_key_downs_are_key() {
    for ch in b'a'..=b'z' {
        assert_eq!(decode(ch as i32), Some(UiInput::Key(ch)));
    }
    for ch in *b"09 -=[;/`" {
        assert_eq!(decode(ch as i32), Some(UiInput::Key(ch)), "{}", ch as char);
    }
}

#[test]
fn unreacted_keys_are_none() {
    let keys = keycodes();
    for i in 1..=15 {
        assert_eq!(decode(keys[&format!("K_F{i}")]), None, "K_F{i}");
    }
    for name in [
        "K_SHIFT",
        "K_CTRL",
        "K_ALT",
        "K_COMMAND",
        "K_CAPSLOCK",
        "K_PAUSE",
        "K_KP_5",
        "K_MOUSE4",
        "K_MOUSE5",
    ] {
        assert_eq!(decode(keys[name]), None, "{name}");
    }
    for i in 5..=32 {
        assert_eq!(decode(keys[&format!("K_JOY{i}")]), None, "K_JOY{i}");
    }
    assert_eq!(decode(-1), None);
    assert_eq!(decode(500), None);
}
