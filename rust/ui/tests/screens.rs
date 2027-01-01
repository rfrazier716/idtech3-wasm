//! The modal screen stack.
//!
//! Oracle: `oracle_menu_stack` transcribes the stack arithmetic of
//! `UI_PushMenu` and `UI_PopMenu` in `engine/code/q3_ui/ui_atoms.c`
//! (dedup pop-back, `MAX_MENUDEPTH`), with the fatal overflow and
//! underflow replaced by `Full` and `Unchanged`.

mod common;

use ui::{FocusState, ScreenStack, StackChange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Main,
    Settings,
    Controls,
    Confirm,
    Credits,
}

/// UI_PushMenu/UI_PopMenu stack arithmetic over menu identities.
struct OracleStack {
    stack: Vec<Screen>,
    capacity: usize,
}

impl OracleStack {
    fn push(&mut self, menu: Screen) -> StackChange {
        // UI_PushMenu: scan for the menu; if found, menusp = i, then
        // the menu is pushed again at i. Overflow is fatal in stock.
        for i in 0..self.stack.len() {
            if self.stack[i] == menu {
                self.stack.truncate(i);
                self.stack.push(menu);
                return StackChange::Returned;
            }
        }
        if self.stack.len() >= self.capacity {
            return StackChange::Full;
        }
        let opened = self.stack.is_empty();
        self.stack.push(menu);
        if opened {
            StackChange::Opened
        } else {
            StackChange::Pushed
        }
    }
    fn pop(&mut self) -> StackChange {
        if self.stack.pop().is_none() {
            StackChange::Unchanged
        } else if self.stack.is_empty() {
            StackChange::Emptied
        } else {
            StackChange::Popped
        }
    }
}

#[test]
fn push_pop_matches_menu_stack() {
    let screens = [
        Screen::Main,
        Screen::Settings,
        Screen::Controls,
        Screen::Confirm,
        Screen::Credits,
    ];
    let mut state = 0x57ac_u64;
    for capacity in [1usize, 3, ScreenStack::<Screen>::STOCK_DEPTH] {
        let mut stack = ScreenStack::new(capacity);
        let mut oracle = OracleStack {
            stack: Vec::new(),
            capacity,
        };
        for _ in 0..3000 {
            let r = common::lcg(&mut state);
            let (got, expect) = if r.is_multiple_of(3) {
                (stack.pop(), oracle.pop())
            } else {
                let screen = screens[(r >> 8) as usize % screens.len()];
                (stack.push(screen), oracle.push(screen))
            };
            assert_eq!(got, expect, "capacity {capacity}");
            assert_eq!(stack.screens(), oracle.stack.as_slice());
            assert_eq!(stack.depth(), oracle.stack.len());
            assert_eq!(stack.top(), oracle.stack.last());
            assert_eq!(stack.is_empty(), oracle.stack.is_empty());
        }
    }
}

#[test]
fn push_existing_returns_to_it() {
    let mut stack = ScreenStack::new(ScreenStack::<Screen>::STOCK_DEPTH);
    assert_eq!(stack.push(Screen::Main), StackChange::Opened);
    assert_eq!(stack.push(Screen::Settings), StackChange::Pushed);
    assert_eq!(stack.push(Screen::Controls), StackChange::Pushed);
    assert_eq!(stack.push(Screen::Settings), StackChange::Returned);
    assert_eq!(stack.screens(), [Screen::Main, Screen::Settings]);
    assert_eq!(
        stack.push(Screen::Settings),
        StackChange::Returned,
        "already top"
    );
    assert_eq!(stack.depth(), 2);
}

#[test]
fn opened_and_emptied_bracket_the_shell() {
    let mut stack = ScreenStack::new(8);
    assert_eq!(stack.push(Screen::Main), StackChange::Opened);
    assert_eq!(stack.push(Screen::Settings), StackChange::Pushed);
    assert_eq!(stack.pop(), StackChange::Popped);
    assert_eq!(stack.pop(), StackChange::Emptied);
    assert_eq!(stack.push(Screen::Main), StackChange::Opened);
    assert_eq!(stack.clear(), StackChange::Emptied);
    assert_eq!(stack.clear(), StackChange::Unchanged);
    assert!(stack.is_empty());
}

#[test]
fn full_refuses() {
    let mut stack = ScreenStack::new(ScreenStack::<u32>::STOCK_DEPTH);
    for i in 0..8 {
        stack.push(i);
    }
    assert_eq!(stack.push(99), StackChange::Full);
    assert_eq!(stack.depth(), 8);
    assert_eq!(stack.top(), Some(&7));
    // Returning to a stacked screen still works when full.
    assert_eq!(stack.push(3), StackChange::Returned);
    assert_eq!(stack.depth(), 4);
    let mut zero = ScreenStack::<u32>::new(0);
    assert_eq!(zero.push(1), StackChange::Full);
}

#[test]
fn pop_empty_is_unchanged() {
    let mut stack = ScreenStack::<Screen>::new(8);
    assert_eq!(stack.pop(), StackChange::Unchanged);
    assert_eq!(stack.pop(), StackChange::Unchanged);
    assert!(stack.is_empty());
}

#[test]
fn replace_swaps_top() {
    let mut stack = ScreenStack::new(8);
    assert_eq!(stack.replace(Screen::Main), StackChange::Opened);
    assert_eq!(stack.push(Screen::Settings), StackChange::Pushed);
    assert_eq!(stack.replace(Screen::Controls), StackChange::Pushed);
    assert_eq!(stack.screens(), [Screen::Main, Screen::Controls]);
    assert_eq!(stack.depth(), 2);
    // Replacing with a screen already lower on the stack returns to
    // it instead of duplicating it, as push does.
    assert_eq!(stack.replace(Screen::Main), StackChange::Returned);
    assert_eq!(stack.screens(), [Screen::Main]);
    assert_eq!(stack.depth(), 1);
}

#[test]
fn per_screen_state_survives() {
    #[derive(Clone, Debug, PartialEq)]
    struct Stateful {
        screen: Screen,
        focus: FocusState,
    }
    let mut stack = ScreenStack::new(8);
    stack.push_by(
        Stateful {
            screen: Screen::Main,
            focus: FocusState {
                active: 2,
                prev: 1,
                pointer: false,
            },
        },
        |s| s.screen,
    );
    stack.push_by(
        Stateful {
            screen: Screen::Settings,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    if let Some(top) = stack.top_mut() {
        top.focus.active = 1;
    }
    assert_eq!(stack.pop(), StackChange::Popped);
    assert_eq!(
        stack.top().unwrap().focus.active,
        2,
        "lower focus as stored"
    );
}

#[test]
fn push_by_dedups_by_identity_not_contents() {
    #[derive(Clone, Debug, PartialEq)]
    struct Stateful {
        screen: Screen,
        focus: FocusState,
    }
    let mut stack = ScreenStack::new(8);
    stack.push_by(
        Stateful {
            screen: Screen::Main,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    // Main's focus moves while it is on the stack.
    stack.top_mut().unwrap().focus.active = 3;
    stack.push_by(
        Stateful {
            screen: Screen::Settings,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    // A fresh Main value (focus reset) pushed by identity returns to
    // the stored Main with its moved focus, as UI_PushMenu compares
    // menu pointers, not contents.
    let change = stack.push_by(
        Stateful {
            screen: Screen::Main,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    assert_eq!(change, StackChange::Returned);
    assert_eq!(stack.depth(), 1);
    assert_eq!(stack.top().unwrap().focus.active, 3);
}

#[test]
fn replace_by_guards_duplicates_by_identity() {
    #[derive(Clone, Debug, PartialEq)]
    struct Stateful {
        screen: Screen,
        focus: FocusState,
    }
    let mut stack = ScreenStack::new(8);
    stack.push_by(
        Stateful {
            screen: Screen::Main,
            focus: FocusState {
                active: 2,
                prev: 1,
                pointer: false,
            },
        },
        |s| s.screen,
    );
    stack.push_by(
        Stateful {
            screen: Screen::Settings,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    // Replacing the top with a lower screen's identity returns to the
    // stored screen, state intact, instead of duplicating it.
    let change = stack.replace_by(
        Stateful {
            screen: Screen::Main,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    assert_eq!(change, StackChange::Returned);
    assert_eq!(stack.depth(), 1);
    assert_eq!(stack.top().unwrap().focus.active, 2);
    // Replacing the top with its own identity updates it in place.
    let change = stack.replace_by(
        Stateful {
            screen: Screen::Main,
            focus: FocusState::default(),
        },
        |s| s.screen,
    );
    assert_eq!(change, StackChange::Pushed);
    assert_eq!(stack.depth(), 1);
    assert_eq!(stack.top().unwrap().focus.active, 0);
}
