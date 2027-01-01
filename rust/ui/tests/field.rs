//! The text field.
//!
//! Oracle: `oracle_mfield` transcribes `MField_KeyDownEvent`,
//! `MField_CharEvent`, `MField_Clear` and `MenuField_Key` in
//! `engine/code/q3_ui/ui_mfield.c` over a C-shaped buffer (NUL
//! terminated, `MAX_EDIT_LINE` 256), with overstrike and the clipboard
//! as test-side values standing in for the traps.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: seeded key and char streams (stock numbers through decode_stock) over seeded widths and maxchars, insert and overstrike: buf, cursor and scroll equal oracle_mfield after every input"]
fn seeded_streams_match_mfield() {}

#[test]
#[ignore = "fill: End on text longer than width: scroll = len - width + 1 (stock)"]
fn end_scroll_quirk_kept() {}

#[test]
#[ignore = "fill: typing into a full maxchars field: stock cursor hold and refusal"]
fn maxchars_holds_cursor_on_last_cell() {}

#[test]
#[ignore = "fill: ctrl-a home, ctrl-e end, ctrl-h backspace, ctrl-c clear; ctrl-v PasteRequested; other < 32 ignored (Silent)"]
fn control_chars() {}

#[test]
#[ignore = "fill: Key(b'a') and Key(b'e') with mods.ctrl: home and end, as MField_KeyDownEvent's tolower(key) arms"]
fn ctrl_key_forms() {}

#[test]
#[ignore = "fill: Insert with shift: PasteRequested; Insert alone toggles overstrike"]
fn shift_insert_requests_paste() {}

#[test]
#[ignore = "fill: paste of bytes with control characters and past max_len: equals feeding oracle_mfield CharEvent byte by byte, stopping where stock stops"]
fn paste_feeds_the_char_path() {}

#[test]
#[ignore = "fill: Upper raises, Lower lowers, NumbersOnly refuses letters with Refused and leaves the field unchanged"]
fn filters_match_menu_field_key() {}

#[test]
#[ignore = "fill: Accept: Submit; Up/Down/Next: UNHANDLED (focus routing)"]
fn accept_submits_and_navigation_falls_through() {}

#[test]
#[ignore = "fill: scroll past the end and width 0: visible() never panics, empty or clamped"]
fn visible_slice_clamps() {}
