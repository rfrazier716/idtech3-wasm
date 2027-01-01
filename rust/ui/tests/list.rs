//! The scrolling list.
//!
//! Oracle: `oracle_scroll_list_key` transcribes `ScrollList_Key` in
//! `engine/code/q3_ui/ui_qmenu.c` for `columns == 1`, returned sounds
//! mapped to `Feedback`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill: seeded counts, heights and input streams (home/end/pgup/pgdn/up/down/wheel): selected and top equal the oracle after every input"]
fn seeded_streams_match_scroll_list_key() {}

#[test]
#[ignore = "fill: wheel up/down moves top by the stock amount, selection unchanged, Scroll(top); at the ends Refused"]
fn wheel_scrolls_without_selecting() {}

#[test]
#[ignore = "fill: up at 0 and down at count-1: Refused, unchanged"]
fn ends_refuse() {}

#[test]
#[ignore = "fill: Press(Primary) with hovered_row Some(r): Select(r) + Moved when changed; None: UNHANDLED"]
fn press_selects_hovered_row() {}

#[test]
#[ignore = "fill: points per row boundary: row top + floor((y - rect.y) / row_height); outside rect or past count: None"]
fn row_at_maps_the_rect() {}

#[test]
#[ignore = "fill: top near the end and count < visible_rows: range never past count"]
fn visible_range_clamps() {}

#[test]
#[ignore = "fill: count shrinks below selected and top: clamped, selection in view; count 0: all zero"]
fn repair_after_count_change() {}

#[test]
#[ignore = "fill: visible_rows 0 or count 0: no panic, no underflow, unhandled or refused per oracle"]
fn zero_rows_is_inert() {}
