//! Focus routing.
//!
//! Oracles: `oracle_navigate` transcribes `Menu_AdjustCursor` and
//! the up/down/tab arms of `Menu_DefaultKey` in
//! `engine/code/q3_ui/ui_qmenu.c`; `oracle_region_test` transcribes the
//! item loop of `UI_MouseEvent` in `engine/code/q3_ui/ui_atoms.c`;
//! `oracle_push_focus` the initial focus loop of `UI_PushMenu`.

mod common;

use ui::{
    Feedback, FocusItem, FocusState, Nav, PointerButton, Rect, Reply, UiInput, WidgetAction,
    hit_test,
};

fn item(x: f32, grayed: bool, inactive: bool, mouse_only: bool) -> FocusItem {
    FocusItem {
        rect: Rect::new(x, 0.0, 100.0, 20.0),
        grayed,
        inactive,
        mouse_only,
    }
}

fn plain(n: usize) -> Vec<FocusItem> {
    (0..n)
        .map(|i| item(i as f32 * 110.0, false, false, false))
        .collect()
}

/// Menu_DefaultKey up/down/tab + Menu_AdjustCursor, signed cursor and
/// cursor_prev as stock keeps them. Returns (cursor, cursor_prev).
fn oracle_navigate(items: &[FocusItem], cursor: i32, dir: i32, wrap_around: bool) -> (i32, i32) {
    let cursor_prev = cursor;
    let mut cursor = cursor + dir;
    let mut wrapped = false;
    'wrap: loop {
        while cursor >= 0 && (cursor as usize) < items.len() {
            let it = &items[cursor as usize];
            if it.grayed || it.mouse_only || it.inactive {
                cursor += dir;
            } else {
                break;
            }
        }
        if dir == 1 {
            if cursor as usize >= items.len() {
                if wrap_around {
                    if wrapped {
                        return (cursor_prev, cursor_prev);
                    }
                    cursor = 0;
                    wrapped = true;
                    continue 'wrap;
                }
                return (cursor_prev, cursor_prev);
            }
        } else if cursor < 0 {
            if wrap_around {
                if wrapped {
                    return (cursor_prev, cursor_prev);
                }
                cursor = items.len() as i32 - 1;
                wrapped = true;
                continue 'wrap;
            }
            return (cursor_prev, cursor_prev);
        }
        return (cursor, cursor_prev);
    }
}

/// UI_MouseEvent region test: first item not grayed/inactive whose
/// bounds contain the cursor, edges included.
fn oracle_region_test(items: &[FocusItem], x: f32, y: f32) -> Option<usize> {
    for (i, m) in items.iter().enumerate() {
        if m.grayed || m.inactive {
            continue;
        }
        if x < m.rect.x || x > m.rect.x + m.rect.w || y < m.rect.y || y > m.rect.y + m.rect.h {
            continue;
        }
        return Some(i);
    }
    None
}

#[test]
fn navigate_matches_adjust_cursor() {
    let mut state = 0xf0c05_u64;
    for _round in 0..60 {
        let n = 1 + (common::lcg(&mut state) % 8) as usize;
        let items: Vec<FocusItem> = (0..n)
            .map(|i| {
                let r = common::lcg(&mut state);
                item(
                    i as f32 * 110.0,
                    r.is_multiple_of(4),
                    r.is_multiple_of(7),
                    r.is_multiple_of(5),
                )
            })
            .collect();
        for wrap in [false, true] {
            let mut focus = FocusState::first(&items);
            let mut oracle_cursor = focus.active as i32;
            for _ in 0..200 {
                let (input, dir) = match common::lcg(&mut state) % 3 {
                    0 => (UiInput::Nav(Nav::Up), -1),
                    1 => (UiInput::Nav(Nav::Down), 1),
                    _ => (UiInput::Nav(Nav::Next), 1),
                };
                let before = focus.active;
                let (cursor, prev) = oracle_navigate(&items, oracle_cursor, dir, wrap);
                oracle_cursor = cursor;
                let reply = focus.navigate(&items, input, wrap);
                assert_eq!(focus.active, cursor as usize, "items {items:?} wrap {wrap}");
                assert_eq!(focus.prev, prev as usize);
                if focus.active != before {
                    assert_eq!(
                        reply,
                        Reply::new(Some(WidgetAction::Focus(focus.active)), Feedback::Moved)
                    );
                } else {
                    assert_eq!(reply, Reply::new(None, Feedback::Silent));
                }
            }
        }
    }
}

#[test]
fn blocked_move_keeps_focus() {
    let items = plain(3);
    let mut focus = FocusState {
        active: 2,
        prev: 1,
        pointer: false,
    };
    let reply = focus.navigate(&items, UiInput::Nav(Nav::Down), false);
    assert_eq!(focus.active, 2);
    assert_eq!(reply, Reply::new(None, Feedback::Silent));
    let mut focus = FocusState {
        active: 0,
        prev: 1,
        pointer: false,
    };
    let reply = focus.navigate(&items, UiInput::Nav(Nav::Up), false);
    assert_eq!(focus.active, 0);
    assert_eq!(reply.feedback, Feedback::Silent);
    // Grayed tail blocks without wrap.
    let mut items = plain(3);
    items[1].grayed = true;
    items[2].inactive = true;
    let mut focus = FocusState {
        active: 0,
        prev: 0,
        pointer: false,
    };
    focus.navigate(&items, UiInput::Nav(Nav::Down), false);
    assert_eq!(focus.active, 0);
}

#[test]
fn wrap_with_nothing_reachable() {
    let items: Vec<FocusItem> = (0..4)
        .map(|i| item(i as f32 * 110.0, true, false, false))
        .collect();
    let mut focus = FocusState {
        active: 1,
        prev: 0,
        pointer: false,
    };
    let reply = focus.navigate(&items, UiInput::Nav(Nav::Down), true);
    assert_eq!(focus.active, 1, "wrapped twice, back to prev");
    assert_eq!(reply.feedback, Feedback::Silent);
    let reply = focus.navigate(&items, UiInput::Nav(Nav::Up), true);
    assert_eq!(focus.active, 1);
    assert_eq!(reply.feedback, Feedback::Silent);
}

#[test]
fn first_matches_push_menu() {
    // UI_PushMenu: first item without GRAYED|MOUSEONLY|INACTIVE.
    let oracle_push_focus = |items: &[FocusItem]| {
        items
            .iter()
            .position(|i| !i.grayed && !i.mouse_only && !i.inactive)
            .unwrap_or(0)
    };
    let mut state = 0x900d_u64;
    for _ in 0..500 {
        let n = (common::lcg(&mut state) % 9) as usize;
        let items: Vec<FocusItem> = (0..n)
            .map(|i| {
                let r = common::lcg(&mut state);
                item(
                    i as f32 * 110.0,
                    r.is_multiple_of(3),
                    r.is_multiple_of(4),
                    r.is_multiple_of(5),
                )
            })
            .collect();
        assert_eq!(FocusState::first(&items).active, oracle_push_focus(&items));
        assert!(!FocusState::first(&items).pointer);
    }
    assert_eq!(FocusState::first(&[]).active, 0);
}

#[test]
fn hit_test_first_match_in_order() {
    let items = vec![
        item(0.0, false, false, false),
        item(50.0, false, false, false), // overlaps the first
        item(300.0, true, false, false),
        item(300.0, false, true, false),
        item(300.0, false, false, true),
    ];
    assert_eq!(hit_test(&items, [75.0, 10.0]), Some(0), "first wins");
    assert_eq!(hit_test(&items, [125.0, 10.0]), Some(1));
    assert_eq!(
        hit_test(&items, [350.0, 10.0]),
        Some(4),
        "grayed/inactive skipped, mouse-only hit"
    );
    assert_eq!(hit_test(&items, [100.0, 20.0]), Some(0), "edges inclusive");
    assert_eq!(hit_test(&items, [100.001, 10.0]), Some(1));
    assert_eq!(hit_test(&items, [250.0, 10.0]), None);
    assert_eq!(hit_test(&items, [f32::NAN, 10.0]), None);
}

#[test]
fn pointer_moved_matches_region_test() {
    let mut state = 0xbeef_u64;
    let items: Vec<FocusItem> = (0..6)
        .map(|i| item(i as f32 * 110.0, i == 2, i == 4, i == 5))
        .collect();
    let mut focus = FocusState::first(&items);
    for _ in 0..2000 {
        let x = (common::lcg(&mut state) % 800) as f32 - 50.0;
        let y = (common::lcg(&mut state) % 60) as f32 - 20.0;
        let before = focus.active;
        let expect = oracle_region_test(&items, x, y);
        let reply = focus.pointer_moved(&items, [x, y]);
        match expect {
            Some(at) => {
                assert_eq!(focus.active, at);
                assert!(focus.pointer);
                if at != before {
                    assert_eq!(
                        reply,
                        Reply::new(Some(WidgetAction::Focus(at)), Feedback::Moved)
                    );
                    assert_eq!(focus.prev, before);
                } else {
                    assert_eq!(reply.feedback, Feedback::Silent);
                }
            }
            None => {
                assert_eq!(focus.active, before, "keyboard focus kept");
                assert!(!focus.pointer);
                assert_eq!(reply, Reply::UNHANDLED);
            }
        }
    }
}

#[test]
fn outside_every_item_drops_pointer_focus_only() {
    let items = plain(3);
    let mut focus = FocusState {
        active: 1,
        prev: 0,
        pointer: true,
    };
    let reply = focus.pointer_moved(&items, [1000.0, 1000.0]);
    assert_eq!(focus.active, 1);
    assert!(!focus.pointer);
    assert_eq!(reply, Reply::UNHANDLED);
}

#[test]
fn activates_by_press_and_accept() {
    let mut items = plain(3);
    items[1].mouse_only = true;
    items[2].grayed = true;
    let press = UiInput::Press(PointerButton::Primary);
    let middle = UiInput::Press(PointerButton::Middle);
    let secondary = UiInput::Press(PointerButton::Secondary);
    let accept = UiInput::Nav(Nav::Accept);
    let mut focus = FocusState {
        active: 0,
        prev: 0,
        pointer: true,
    };
    assert!(focus.activates(&items, press));
    assert!(focus.activates(&items, middle));
    assert!(!focus.activates(&items, secondary));
    assert!(focus.activates(&items, accept));
    focus.pointer = false;
    assert!(!focus.activates(&items, press), "press needs pointer focus");
    assert!(!focus.activates(&items, middle));
    assert!(focus.activates(&items, accept), "accept needs no pointer");
    focus.active = 1;
    focus.pointer = true;
    assert!(focus.activates(&items, press), "mouse-only press activates");
    assert!(!focus.activates(&items, accept), "accept skips mouse-only");
    focus.active = 2;
    assert!(!focus.activates(&items, press), "grayed never");
    assert!(!focus.activates(&items, accept));
    focus.active = 99;
    assert!(!focus.activates(&items, accept));
}

#[test]
fn cancel_replies_out() {
    let items = plain(2);
    let mut focus = FocusState::first(&items);
    let reply = focus.navigate(&items, UiInput::Nav(Nav::Cancel), true);
    assert_eq!(reply, Reply::new(Some(WidgetAction::Cancel), Feedback::Out));
    let reply = focus.navigate(&items, UiInput::Press(PointerButton::Secondary), true);
    assert_eq!(reply, Reply::UNHANDLED);
}

#[test]
fn repair_after_list_change() {
    let items = plain(5);
    let mut focus = FocusState {
        active: 4,
        prev: 0,
        pointer: true,
    };
    focus.repair(&items[..3]);
    assert_eq!(focus.active, 2, "shrunk past active: nearest backward");
    let mut items = plain(5);
    items[2].grayed = true;
    let mut focus = FocusState {
        active: 2,
        prev: 0,
        pointer: true,
    };
    focus.repair(&items);
    assert_eq!(focus.active, 3, "grayed: nearest forward");
    assert!(!focus.pointer);
    items[3].inactive = true;
    items[4].mouse_only = true;
    let mut focus = FocusState {
        active: 2,
        prev: 0,
        pointer: false,
    };
    focus.repair(&items);
    assert_eq!(focus.active, 1, "forward unreachable: backward");
    // A valid mouse-only focus under the pointer is kept.
    let mut focus = FocusState {
        active: 4,
        prev: 0,
        pointer: true,
    };
    focus.repair(&items);
    assert_eq!(focus.active, 4);
    assert!(focus.pointer);
    let mut focus = FocusState {
        active: 3,
        prev: 2,
        pointer: true,
    };
    focus.repair(&[]);
    assert_eq!(focus, FocusState::default());
}

#[test]
fn empty_list_still_cancels() {
    // Menu_DefaultKey pops on escape before its empty-menu check, so a
    // screen with no items can still be backed out of.
    let mut focus = FocusState::default();
    assert_eq!(
        focus.navigate(&[], UiInput::Nav(Nav::Cancel), true),
        Reply::new(Some(WidgetAction::Cancel), Feedback::Out)
    );
    for input in [
        UiInput::Nav(Nav::Up),
        UiInput::Nav(Nav::Down),
        UiInput::Nav(Nav::Next),
        UiInput::Nav(Nav::Accept),
    ] {
        assert_eq!(
            focus.navigate(&[], input, true),
            Reply::UNHANDLED,
            "{input:?}"
        );
    }
    assert_eq!(focus.pointer_moved(&[], [0.0, 0.0]), Reply::UNHANDLED);
    assert!(!focus.activates(&[], UiInput::Nav(Nav::Accept)));
    focus.repair(&[]);
    assert_eq!(hit_test(&[], [0.0, 0.0]), None);
}
