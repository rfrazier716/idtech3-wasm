//! The scrolling list.
//!
//! Oracle: `oracle_scroll_list_key` transcribes `ScrollList_Key` in
//! `engine/code/q3_ui/ui_qmenu.c` for `columns == 1`, returned sounds
//! mapped to `Feedback` (move, buzz, null, none).

mod common;

use ui::{Feedback, ListState, Nav, PointerButton, Rect, Reply, UiInput, WidgetAction};

/// ScrollList_Key, columns == 1. State is (curvalue, top); sounds:
/// move 1, buzz 2, null 3, none 0. The mouse arm needs the hovered
/// index stock computes from the cursor; `hovered` stands in for
/// QMF_HASMOUSEFOCUS plus a cursor inside the list rect.
fn oracle_scroll_list_key(
    state: &mut (i32, i32),
    numitems: i32,
    height: i32,
    input: UiInput,
    hovered: Option<i32>,
) -> i32 {
    let (cur, top) = state;
    match input {
        UiInput::Press(PointerButton::Primary) => match hovered {
            Some(index) => {
                if *top + index < numitems {
                    let old = *cur;
                    *cur = *top + index;
                    if old != *cur {
                        return 1;
                    }
                }
                3 // absorbed, silent
            }
            None => 0,
        },
        UiInput::Nav(Nav::Home) => {
            let old = *cur;
            *cur = 0;
            *top = 0;
            if old != *cur { 1 } else { 2 }
        }
        UiInput::Nav(Nav::End) => {
            let old = *cur;
            *cur = numitems - 1;
            *top = *cur - (height - 1);
            if *top < 0 {
                *top = 0;
            }
            if old != *cur { 1 } else { 2 }
        }
        UiInput::Nav(Nav::PageUp) => {
            if *cur > 0 {
                *cur -= height - 1;
                if *cur < 0 {
                    *cur = 0;
                }
                *top = *cur;
                1
            } else {
                2
            }
        }
        UiInput::Nav(Nav::PageDown) => {
            if *cur < numitems - 1 {
                *cur += height - 1;
                if *cur > numitems - 1 {
                    *cur = numitems - 1;
                }
                *top = *cur - (height - 1);
                if *top < 0 {
                    *top = 0;
                }
                1
            } else {
                2
            }
        }
        UiInput::Wheel(n) if n > 0 => {
            if *top > 0 {
                let scroll = if height < 6 { 1 } else { 3 };
                *top -= scroll;
                if *top < 0 {
                    *top = 0;
                }
                3
            } else {
                2
            }
        }
        UiInput::Wheel(n) if n < 0 => {
            if *top < numitems - height {
                let scroll = if height < 6 { 1 } else { 3 };
                *top += scroll;
                if *top > numitems - height {
                    *top = numitems - height;
                }
                3
            } else {
                2
            }
        }
        UiInput::Nav(Nav::Up) => {
            if *cur == 0 {
                2
            } else {
                *cur -= 1;
                if *cur < *top {
                    *top -= 1;
                }
                1
            }
        }
        UiInput::Nav(Nav::Down) => {
            if *cur == numitems - 1 {
                2
            } else {
                *cur += 1;
                if *cur >= *top + height {
                    *top += 1;
                }
                1
            }
        }
        UiInput::Nav(Nav::Left | Nav::Right) => 3,
        _ => 0,
    }
}

fn feedback_of(sound: i32) -> Feedback {
    match sound {
        1 => Feedback::Moved,
        2 => Feedback::Refused,
        3 => Feedback::Silent,
        _ => Feedback::Unhandled,
    }
}

#[test]
fn seeded_streams_match_scroll_list_key() {
    let inputs = [
        UiInput::Nav(Nav::Home),
        UiInput::Nav(Nav::End),
        UiInput::Nav(Nav::PageUp),
        UiInput::Nav(Nav::PageDown),
        UiInput::Nav(Nav::Up),
        UiInput::Nav(Nav::Down),
        UiInput::Nav(Nav::Left),
        UiInput::Nav(Nav::Right),
        UiInput::Wheel(1),
        UiInput::Wheel(-1),
    ];
    let mut state = 0x1157_u64;
    for (count, height) in [
        (1usize, 1usize),
        (3, 10),
        (10, 10),
        (60, 10),
        (25, 4),
        (100, 6),
    ] {
        let mut list = ListState::new(height);
        let mut oracle = (0i32, 0i32);
        for _ in 0..3000 {
            let input = inputs[(common::lcg(&mut state) % inputs.len() as u64) as usize];
            let sound =
                oracle_scroll_list_key(&mut oracle, count as i32, height as i32, input, None);
            let reply = list.step(count, input, None);
            assert_eq!(
                (list.selected, list.top),
                (oracle.0 as usize, oracle.1 as usize),
                "count {count} height {height} input {input:?}"
            );
            // Home/end that only move top report Scroll with the buzz;
            // everything else maps sound to feedback directly.
            assert_eq!(reply.feedback, feedback_of(sound), "{input:?}");
            match sound {
                1 => assert_eq!(reply.action, Some(WidgetAction::Select(list.selected))),
                3 if matches!(input, UiInput::Wheel(_)) => {
                    assert_eq!(reply.action, Some(WidgetAction::Scroll(list.top)))
                }
                _ => {}
            }
        }
    }
}

#[test]
fn wheel_scrolls_without_selecting() {
    let mut list = ListState::new(10);
    let reply = list.step(60, UiInput::Wheel(-1), None);
    assert_eq!(list.top, 3, "height >= 6 scrolls 3");
    assert_eq!(list.selected, 0);
    assert_eq!(
        reply,
        Reply::new(Some(WidgetAction::Scroll(3)), Feedback::Silent)
    );
    let reply = list.step(60, UiInput::Wheel(1), None);
    assert_eq!(list.top, 0);
    assert_eq!(reply.action, Some(WidgetAction::Scroll(0)));
    let reply = list.step(60, UiInput::Wheel(1), None);
    assert_eq!(reply.feedback, Feedback::Refused, "at the top");
    list.top = 50;
    let reply = list.step(60, UiInput::Wheel(-1), None);
    assert_eq!(list.top, 50, "count - height is the floor");
    assert_eq!(reply.feedback, Feedback::Refused);
    // Small heights scroll one at a time.
    let mut list = ListState::new(4);
    list.step(60, UiInput::Wheel(-1), None);
    assert_eq!(list.top, 1);
}

#[test]
fn ends_refuse() {
    let mut list = ListState::new(10);
    let reply = list.step(5, UiInput::Nav(Nav::Up), None);
    assert_eq!(reply, Reply::new(None, Feedback::Refused));
    assert_eq!((list.selected, list.top), (0, 0));
    list.selected = 4;
    let reply = list.step(5, UiInput::Nav(Nav::Down), None);
    assert_eq!(reply.feedback, Feedback::Refused);
    assert_eq!(list.selected, 4);
}

#[test]
fn press_selects_hovered_row() {
    let mut list = ListState::new(10);
    list.top = 20;
    let reply = list.step(60, UiInput::Press(PointerButton::Primary), Some(25));
    assert_eq!(list.selected, 25);
    assert_eq!(
        reply,
        Reply::new(Some(WidgetAction::Select(25)), Feedback::Moved)
    );
    let reply = list.step(60, UiInput::Press(PointerButton::Primary), Some(25));
    assert_eq!(reply, Reply::new(None, Feedback::Silent), "absorbed");
    // A primary press with no row under it is absorbed silently
    // (stock menu_null_sound under mouse focus), not routed on to
    // activate the list.
    let reply = list.step(60, UiInput::Press(PointerButton::Primary), None);
    assert_eq!(reply, Reply::new(None, Feedback::Silent));
    let reply = list.step(60, UiInput::Press(PointerButton::Primary), Some(60));
    assert_eq!(reply, Reply::new(None, Feedback::Silent), "past count");
    let reply = list.step(60, UiInput::Press(PointerButton::Middle), Some(30));
    assert_eq!(reply, Reply::UNHANDLED);
    assert_eq!(list.selected, 25);
}

#[test]
fn row_at_maps_the_rect() {
    let mut list = ListState::new(10);
    list.top = 20;
    let rect = Rect::new(100.0, 50.0, 200.0, 160.0);
    assert_eq!(list.row_at(rect, 16.0, 60, [100.0, 50.0]), Some(20));
    assert_eq!(list.row_at(rect, 16.0, 60, [150.0, 65.999]), Some(20));
    assert_eq!(list.row_at(rect, 16.0, 60, [150.0, 66.0]), Some(21));
    assert_eq!(list.row_at(rect, 16.0, 60, [300.0, 209.0]), Some(29));
    assert_eq!(
        list.row_at(rect, 16.0, 60, [99.0, 100.0]),
        None,
        "left of rect"
    );
    assert_eq!(
        list.row_at(rect, 16.0, 60, [301.0, 100.0]),
        None,
        "right of rect"
    );
    assert_eq!(
        list.row_at(rect, 16.0, 60, [150.0, 49.0]),
        None,
        "above rect"
    );
    assert_eq!(
        list.row_at(rect, 16.0, 25, [150.0, 150.0]),
        None,
        "past count"
    );
    // Bottom edge: stock's edge-inclusive test would select row 30,
    // which is not drawn (visible 20..30); the crate excludes it.
    assert_eq!(
        list.row_at(rect, 16.0, 60, [150.0, 210.0]),
        None,
        "bottom edge is past the last drawn row"
    );
    assert_eq!(list.row_at(rect, 0.0, 60, [150.0, 100.0]), None);
    assert_eq!(list.row_at(rect, f32::NAN, 60, [150.0, 100.0]), None);
}

#[test]
fn visible_range_clamps() {
    let mut list = ListState::new(10);
    list.top = 55;
    assert_eq!(list.visible(60), 55..60);
    list.top = 0;
    assert_eq!(list.visible(4), 0..4, "count below height");
    list.top = 100;
    assert_eq!(list.visible(60), 60..60, "top past count");
    list.visible_rows = 0;
    list.top = 5;
    assert_eq!(list.visible(60), 5..5);
}

#[test]
fn repair_after_count_change() {
    let mut list = ListState {
        selected: 59,
        top: 50,
        visible_rows: 10,
    };
    list.repair(20);
    assert_eq!(list.selected, 19);
    assert_eq!(list.top, 10);
    assert!(list.visible(20).contains(&list.selected));
    let mut list = ListState {
        selected: 5,
        top: 40,
        visible_rows: 10,
    };
    list.repair(60);
    assert_eq!(list.top, 5, "selection scrolled into view");
    let mut list = ListState {
        selected: 59,
        top: 0,
        visible_rows: 10,
    };
    list.repair(60);
    assert_eq!(list.top, 50);
    let mut list = ListState {
        selected: 59,
        top: 50,
        visible_rows: 10,
    };
    list.repair(0);
    assert_eq!((list.selected, list.top), (0, 0));
}

#[test]
fn zero_rows_is_inert() {
    for (count, height) in [(0usize, 10usize), (10, 0), (0, 0)] {
        let mut list = ListState::new(height);
        for input in [
            UiInput::Nav(Nav::Home),
            UiInput::Nav(Nav::End),
            UiInput::Nav(Nav::PageUp),
            UiInput::Nav(Nav::PageDown),
            UiInput::Nav(Nav::Up),
            UiInput::Nav(Nav::Down),
            UiInput::Wheel(1),
            UiInput::Wheel(-1),
        ] {
            let reply = list.step(count, input, None);
            assert!(
                matches!(
                    reply.feedback,
                    Feedback::Refused | Feedback::Silent | Feedback::Moved
                ),
                "{count} {height} {input:?} -> {reply:?}"
            );
            if count == 0 {
                assert_eq!((list.selected, list.top), (0, 0));
            }
        }
        assert_eq!(
            list.step(count, UiInput::Press(PointerButton::Primary), None),
            Reply::new(None, Feedback::Silent),
            "primary press is absorbed"
        );
        list.repair(count);
    }
}

#[test]
fn hostile_sizes_do_not_overflow() {
    // visible_rows past i64::MAX, extreme selected/top/count geometry:
    // saturating arithmetic, no debug panic or release wrap.
    for visible_rows in [1usize << 63, usize::MAX] {
        let mut list = ListState {
            selected: 5,
            top: 0,
            visible_rows,
        };
        for input in [
            UiInput::Nav(Nav::End),
            UiInput::Nav(Nav::PageUp),
            UiInput::Nav(Nav::PageDown),
            UiInput::Nav(Nav::Down),
            UiInput::Nav(Nav::Up),
            UiInput::Wheel(1),
            UiInput::Wheel(-1),
            UiInput::Nav(Nav::Home),
        ] {
            list.step(60, input, None);
            assert!(list.selected < 60, "{visible_rows} {input:?} {list:?}");
            assert!(list.top < 60, "{visible_rows} {input:?} {list:?}");
        }
        list.repair(60);
        assert!(list.selected < 60 && list.top < 60);
    }
    let mut list = ListState {
        selected: usize::MAX,
        top: usize::MAX,
        visible_rows: usize::MAX,
    };
    list.step(60, UiInput::Nav(Nav::Down), None);
    assert!(list.selected < 60 && list.top <= 60, "{list:?}");
    list.repair(60);
    assert!(list.selected < 60 && list.top < 60, "{list:?}");
    // Extreme geometry in row_at: tiny row height, huge top.
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let list = ListState::new(10);
    assert_eq!(list.row_at(rect, 1e-30, 60, [50.0, 50.0]), None);
    let mut list = ListState::new(10);
    list.top = usize::MAX;
    assert_eq!(list.row_at(rect, 16.0, 60, [50.0, 50.0]), None);
}
