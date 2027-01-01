//! The modal screen stack.
//!
//! Oracle: `oracle_menu_stack` transcribes the stack arithmetic of
//! `UI_PushMenu` and `UI_PopMenu` in `engine/code/q3_ui/ui_atoms.c`
//! (dedup pop-back, `MAX_MENUDEPTH`), with the fatal overflow and
//! underflow replaced by `Full` and `Unchanged`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill: seeded push/pop streams over a small screen enum: stack contents equal the oracle's, StackChange as documented"]
fn push_pop_matches_menu_stack() {}

#[test]
#[ignore = "fill: push A, B, C, then B: stack A, B; Returned"]
fn push_existing_returns_to_it() {}

#[test]
#[ignore = "fill: first push: Opened; popping the last: Emptied; clear: Emptied, then Unchanged"]
fn opened_and_emptied_bracket_the_shell() {}

#[test]
#[ignore = "fill: capacity STOCK_DEPTH: ninth distinct push Full, stack unchanged"]
fn full_refuses() {}

#[test]
#[ignore = "fill: pop on empty: Unchanged, no panic"]
fn pop_empty_is_unchanged() {}

#[test]
#[ignore = "fill: replace on non-empty: top swapped, depth kept; on empty: Opened"]
fn replace_swaps_top() {}

#[test]
#[ignore = "fill: screens carrying a FocusState: popping back restores the lower screen's focus as stored"]
fn per_screen_state_survives() {}

#[test]
#[ignore = "fill: push_by keyed on the screen kind: push Main, move Main's focus, push Settings, push_by Main again: Returned, depth 1, Main's moved focus kept (identity, not contents, as UI_PushMenu compares menu pointers)"]
fn push_by_dedups_by_identity_not_contents() {}
