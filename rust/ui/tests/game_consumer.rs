//! Plays the game consumer end to end.
//!
//! A test `ClientGame`-shaped struct owns a `ScreenStack` of its own
//! screen enum, a `FocusState` per screen, a `TextFieldState` (player
//! name), a `ListState` (server rows from a fake list), a slider value
//! and a toggle, plus a `PointerCursor`. Its `shell_frame` builds a
//! `Canvas` over a `RecordingDraw` at 640x480 Center and draws the top
//! screen with `fill_rect`, `draw_border`, `draw_text` and `draw_bar`;
//! its `key_event` decodes with `decode_stock` and routes widget first,
//! then focus, exactly as a game would; its `pointer_event` moves the
//! cursor and calls `pointer_moved`. Host calls the game would make
//! (catcher, cursor mode, commands, sounds) are recorded as the test
//! game's own log from `StackChange`, `WidgetAction` and `Feedback`; the
//! crate makes none. Its `session_frame` draws a HUD with left-, center-
//! and right-anchored elements on a 1600x900 display.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: Escape opens Main (Opened -> game sets catcher); down/enter into Settings; slider and toggle changed by keys; Escape back (Returned/Popped); Escape to Emptied -> game releases catcher: the recorded game log matches the expected sequence"]
fn shell_menu_flow() {}

#[test]
#[ignore = "fill: at 1600x900 and 1280x720 (#132 viewports): pointer driven to each drawn button's physical center through PointerEvents activates that button"]
fn pointer_clicks_hit_what_is_drawn() {}

#[test]
#[ignore = "fill: typed chars, backspace, home/end, paste through PasteRequested, accept: field contents and Submit as expected"]
fn name_field_edits_and_submits() {}

#[test]
#[ignore = "fill: 60 fake rows in a 10-row list: wheel, pgdn, end, click a row: Select and drawn rows agree"]
fn server_list_scrolls() {}

#[test]
#[ignore = "fill: session_frame on 1600x900: left element at physical x from 0, right element ending at 1600, centered crosshair at 800; draw_text of a colored name with shadow"]
fn hud_anchors_in_one_frame() {}

#[test]
#[ignore = "fill: shell state kept across a session_begin/session_end cycle: stack, focus and field unchanged"]
fn shell_state_survives_session() {}

#[test]
#[ignore = "fill: the fake host counts catcher/cursor/command/sound calls made during ui calls: zero; all come from the test game's own code"]
fn crate_makes_no_host_calls() {}
