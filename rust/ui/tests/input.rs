//! Stock key decoding.
//!
//! Oracle: the numbering is read at test time from
//! `engine/code/client/keycodes.h` (the `keyNum_t` enum and
//! `K_CHAR_FLAG`), so the table in `input.rs` is checked against the C
//! header, not against itself; the activate sets are from
//! `Menu_DefaultKey` in `engine/code/q3_ui/ui_qmenu.c`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: parse keyNum_t from keycodes.h; every key decode_stock names decodes from the header's number"]
fn numbering_matches_keycodes_h() {}

#[test]
#[ignore = "fill: key | 1024 for 0..=255: Char(key), control characters included (ctrl-h is 8)"]
fn char_flag_decodes_to_char() {}

#[test]
#[ignore = "fill: down false for every key: None"]
fn releases_are_none() {}

#[test]
#[ignore = "fill: arrows, home, end, pgup, pgdn, ins, del and their K_KP_ twins decode to the same Nav"]
fn navigation_and_keypad_twins() {}

#[test]
#[ignore = "fill: K_ENTER, K_KP_ENTER, K_JOY1..4, K_AUX1..16: Accept; K_ESCAPE: Cancel; K_TAB: Next; K_BACKSPACE: Backspace"]
fn activate_set_matches_menu_default_key() {}

#[test]
#[ignore = "fill: K_MOUSE1/2/3: Press(Primary/Secondary/Middle); K_MWHEELUP/DOWN: Wheel(1)/Wheel(-1)"]
fn mouse_and_wheel() {}

#[test]
#[ignore = "fill: lowercase ASCII key downs other than the named ones: Key(byte)"]
fn printable_key_downs_are_key() {}

#[test]
#[ignore = "fill: F1..F15, K_SHIFT, K_CTRL, K_ALT, K_JOY5 and up, K_COMMAND: None"]
fn unreacted_keys_are_none() {}
