//! Keyboard and pointer focus over the game's item list.
//!
//! Immediate mode: each frame the game lists its screen's items in
//! order as [`FocusItem`]s (the rect it draws at, and three flags); the
//! list is the game's, rebuilt or kept as it likes. [`FocusState`] is
//! the only thing that persists: which item has focus and whether the
//! pointer is over it. It lives on the game, one per screen (stock
//! keeps `cursor` per `menuframework_s`).
//!
//! C is the spec: `Menu_AdjustCursor` and the up, down and tab arms of
//! `Menu_DefaultKey` in `engine/code/q3_ui/ui_qmenu.c` (keyboard moves
//! skip grayed, mouse-only and inactive items, wrap only when asked,
//! and fall back to the previous item when nothing is reachable); the
//! region test in `UI_MouseEvent` in `engine/code/q3_ui/ui_atoms.c`
//! (first item in list order whose bounds contain the cursor, edges
//! included, skipping grayed and inactive; outside every item the
//! focused item loses pointer focus but keeps keyboard focus); the
//! initial focus in `UI_PushMenu` (first keyboard-reachable item).
//! Activation follows `Menu_DefaultKey`: a primary or middle press
//! (`K_MOUSE1`, `K_MOUSE3`) activates only under pointer focus, accept
//! only an item that is not mouse-only.

use crate::canvas::Rect;
use crate::input::{Nav, PointerButton, UiInput};
use crate::widget::Reply;
use crate::widget::{Feedback, WidgetAction};

/// One item as focus routing sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FocusItem {
    /// Virtual bounds, in the canvas space the cursor moves in.
    pub rect: Rect,
    /// Drawn but refusing input (stock `QMF_GRAYED`).
    pub grayed: bool,
    /// Never focused (stock `QMF_INACTIVE`: labels, art).
    pub inactive: bool,
    /// Pointer only; keyboard moves skip it (stock `QMF_MOUSEONLY`).
    pub mouse_only: bool,
}

/// The first item in list order containing `pos`, edges included,
/// skipping grayed and inactive items.
pub fn hit_test(items: &[FocusItem], pos: [f32; 2]) -> Option<usize> {
    items
        .iter()
        .position(|item| !item.grayed && !item.inactive && item.rect.contains(pos))
}

/// Which item has focus. Game-owned, per screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusState {
    /// Focused item index into the game's list.
    pub active: usize,
    /// Focus before the last move (stock `cursor_prev`).
    pub prev: usize,
    /// Whether the pointer is over the focused item (stock
    /// `QMF_HASMOUSEFOCUS`).
    pub pointer: bool,
}

impl FocusState {
    /// Focus on the first keyboard-reachable item, or 0 with none
    /// (stock `UI_PushMenu`).
    pub fn first(items: &[FocusItem]) -> Self {
        let active = items
            .iter()
            .position(|item| !item.grayed && !item.mouse_only && !item.inactive)
            .unwrap_or(0);
        Self {
            active,
            prev: 0,
            pointer: false,
        }
    }

    /// Up, down and next: moves keyboard focus, wrapping when `wrap`
    /// (stock `wrapAround`). Replies `Focus(i)` with `Moved` when it
    /// moved and `Silent` when blocked. Cancel replies `Cancel` with
    /// `Out` (stock `Menu_DefaultKey` pops on escape; the game pops its
    /// [`crate::ScreenStack`], and decides whether a secondary press
    /// cancels too, as stock `K_MOUSE2` does). Any other input is
    /// unhandled.
    pub fn navigate(&mut self, items: &[FocusItem], input: UiInput, wrap: bool) -> Reply {
        // Cancel first: stock Menu_DefaultKey pops on escape before
        // its empty-menu check, so an itemless screen backs out.
        if input == UiInput::Nav(Nav::Cancel) {
            return Reply::new(Some(WidgetAction::Cancel), Feedback::Out);
        }
        if items.is_empty() {
            return Reply::UNHANDLED;
        }
        let dir: i64 = match input {
            UiInput::Nav(Nav::Up) => -1,
            UiInput::Nav(Nav::Down | Nav::Next) => 1,
            _ => return Reply::UNHANDLED,
        };
        // Menu_DefaultKey sets cursor_prev, steps, then
        // Menu_AdjustCursor skips unreachable items, wrapping at most
        // once and falling back to cursor_prev.
        let start = self.active.min(items.len() - 1);
        self.prev = start;
        let mut cursor = start as i64 + dir;
        let mut wrapped = false;
        let landed = loop {
            while cursor >= 0 && (cursor as usize) < items.len() {
                let item = &items[cursor as usize];
                if item.grayed || item.mouse_only || item.inactive {
                    cursor += dir;
                } else {
                    break;
                }
            }
            if cursor >= 0 && (cursor as usize) < items.len() {
                break cursor as usize;
            }
            if !wrap || wrapped {
                break start;
            }
            wrapped = true;
            cursor = if dir == 1 { 0 } else { items.len() as i64 - 1 };
        };
        self.active = landed;
        if landed != start {
            Reply::new(Some(WidgetAction::Focus(landed)), Feedback::Moved)
        } else {
            Reply::new(None, Feedback::Silent)
        }
    }

    /// The pointer is at virtual `pos`: focus follows it into an item
    /// (`Focus(i)` with `Moved` when focus changed), and pointer focus
    /// drops outside every item. Call after [`crate::PointerCursor`]
    /// moved.
    pub fn pointer_moved(&mut self, items: &[FocusItem], pos: [f32; 2]) -> Reply {
        match hit_test(items, pos) {
            Some(at) => {
                self.pointer = true;
                if at != self.active {
                    self.prev = self.active;
                    self.active = at;
                    Reply::new(Some(WidgetAction::Focus(at)), Feedback::Moved)
                } else {
                    Reply::new(None, Feedback::Silent)
                }
            }
            None => {
                self.pointer = false;
                Reply::UNHANDLED
            }
        }
    }

    /// Whether `input` activates the focused item: a primary or middle
    /// press under pointer focus, or accept on an item that is not mouse-only;
    /// never a grayed or inactive item.
    pub fn activates(&self, items: &[FocusItem], input: UiInput) -> bool {
        let Some(item) = items.get(self.active) else {
            return false;
        };
        if item.grayed || item.inactive {
            return false;
        }
        match input {
            UiInput::Press(PointerButton::Primary | PointerButton::Middle) => self.pointer,
            UiInput::Nav(Nav::Accept) => !item.mouse_only,
            _ => false,
        }
    }

    /// Repairs focus after the item list changed: an out-of-range or
    /// unreachable focus moves to the nearest reachable item forward,
    /// then backward.
    pub fn repair(&mut self, items: &[FocusItem]) {
        if items.is_empty() {
            *self = Self::default();
            return;
        }
        // A mouse-only item under the pointer is a valid focus; only
        // an out-of-range, grayed or inactive focus needs repair.
        if let Some(item) = items.get(self.active)
            && !item.grayed
            && !item.inactive
        {
            return;
        }
        let from = self.active.min(items.len() - 1);
        let reachable = |item: &FocusItem| !item.grayed && !item.mouse_only && !item.inactive;
        let found = (from..items.len())
            .find(|&i| reachable(&items[i]))
            .or_else(|| (0..from).rev().find(|&i| reachable(&items[i])));
        self.prev = from;
        self.active = found.unwrap_or(0);
        self.pointer = false;
    }
}
