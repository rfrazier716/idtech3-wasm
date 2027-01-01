//! Focus routing.
//!
//! Oracles: `oracle_adjust_cursor` transcribes `Menu_AdjustCursor` and
//! the up/down/tab arms of `Menu_DefaultKey` in
//! `engine/code/q3_ui/ui_qmenu.c`; `oracle_region_test` transcribes the
//! item loop of `UI_MouseEvent` in `engine/code/q3_ui/ui_atoms.c`;
//! `oracle_push_focus` the initial focus loop of `UI_PushMenu`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill: seeded item lists with grayed/inactive/mouse-only flags, wrap on and off, seeded up/down/next streams: active and prev equal the oracle each step"]
fn navigate_matches_adjust_cursor() {}

#[test]
#[ignore = "fill: no reachable item in the direction without wrap: focus unchanged, Silent, no action"]
fn blocked_move_keeps_focus() {}

#[test]
#[ignore = "fill: all items unreachable, wrap on: focus returns to prev (stock wrapped-twice branch), no infinite loop"]
fn wrap_with_nothing_reachable() {}

#[test]
#[ignore = "fill: first reachable item; none reachable: 0"]
fn first_matches_push_menu() {}

#[test]
#[ignore = "fill: overlapping items: the first in list order wins; grayed and inactive skipped; edges inclusive"]
fn hit_test_first_match_in_order() {}

#[test]
#[ignore = "fill: seeded cursor paths over seeded layouts: active and pointer flag equal oracle_region_test; Focus(i) + Moved only when focus changed"]
fn pointer_moved_matches_region_test() {}

#[test]
#[ignore = "fill: pointer leaves all items: pointer false, active unchanged, unhandled"]
fn outside_every_item_drops_pointer_focus_only() {}

#[test]
#[ignore = "fill: Press(Primary) and Press(Middle) only with pointer focus, Press(Secondary) never; Accept not on mouse_only; never grayed or inactive (Menu_DefaultKey K_MOUSE1/K_MOUSE3 and K_ENTER arms)"]
fn activates_by_press_and_accept() {}

#[test]
#[ignore = "fill: Nav::Cancel: Cancel action with Out; Press(Secondary) unhandled (game policy)"]
fn cancel_replies_out() {}

#[test]
#[ignore = "fill: list shrinks past active, or active becomes grayed: nearest reachable forward then backward; empty list: 0"]
fn repair_after_list_change() {}

#[test]
#[ignore = "fill: every method over an empty item list: no panic, unhandled"]
fn empty_list_is_inert() {}
