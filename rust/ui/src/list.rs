//! Scrollable single-column lists.
//!
//! C is the spec: `ScrollList_Key` in `engine/code/q3_ui/ui_qmenu.c`,
//! single-column arms (`columns == 1`): home, end, page up and down by
//! `height - 1`, wheel scrolling by the stock amount without moving the
//! selection, up and down with the stock `top` follow and buzz at the
//! ends, and a primary press selecting the row under the pointer.
//! Multi-column grids are not carried: a game that wants one lays rows
//! of cells out itself over [`ListState`] indices.
//!
//! The list holds no items: the game passes the item count each call
//! and draws rows `top..top + visible_rows` itself.

use core::ops::Range;

use crate::canvas::Rect;
use crate::input::{Nav, PointerButton, UiInput};
use crate::widget::Reply;
use crate::widget::{Feedback, WidgetAction};

/// A list's selection and scroll. Game-owned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListState {
    /// Selected row.
    pub selected: usize,
    /// First visible row (stock `top`).
    pub top: usize,
    /// Rows drawn at once (stock `height`).
    pub visible_rows: usize,
}

impl ListState {
    pub fn new(visible_rows: usize) -> Self {
        Self {
            selected: 0,
            top: 0,
            visible_rows,
        }
    }

    /// One input over `count` items. `hovered_row` is the row under the
    /// pointer, from [`Self::row_at`], for a primary press. Replies
    /// `Select(row)` when the selection moved, `Scroll(top)` when only
    /// the view moved.
    pub fn step(&mut self, count: usize, input: UiInput, hovered_row: Option<usize>) -> Reply {
        // ScrollList_Key, columns == 1, in signed arithmetic so the
        // stock end cases (count 0, height 0) cannot underflow.
        let h = self.visible_rows as i64;
        let n = count as i64;
        let mut sel = self.selected as i64;
        let mut top = self.top as i64;
        if n > 0 {
            sel = sel.min(n - 1);
        }
        let old_sel = sel;
        let old_top = top;
        let reply = match input {
            UiInput::Press(PointerButton::Primary) => match hovered_row {
                Some(row) if (row as i64) < n => {
                    sel = row as i64;
                    if sel != old_sel {
                        Reply::new(Some(WidgetAction::Select(sel as usize)), Feedback::Moved)
                    } else {
                        Reply::new(None, Feedback::Silent)
                    }
                }
                _ => return Reply::UNHANDLED,
            },
            UiInput::Nav(Nav::Home) => {
                sel = 0;
                top = 0;
                if sel != old_sel {
                    Reply::new(Some(WidgetAction::Select(0)), Feedback::Moved)
                } else if top != old_top {
                    Reply::new(Some(WidgetAction::Scroll(0)), Feedback::Refused)
                } else {
                    Reply::new(None, Feedback::Refused)
                }
            }
            UiInput::Nav(Nav::End) => {
                if n == 0 {
                    return Reply::new(None, Feedback::Refused);
                }
                sel = n - 1;
                top = sel - (h - 1);
                if top < 0 {
                    top = 0;
                }
                if sel != old_sel {
                    Reply::new(Some(WidgetAction::Select(sel as usize)), Feedback::Moved)
                } else if top != old_top {
                    Reply::new(Some(WidgetAction::Scroll(top as usize)), Feedback::Refused)
                } else {
                    Reply::new(None, Feedback::Refused)
                }
            }
            UiInput::Nav(Nav::PageUp) => {
                if sel > 0 {
                    sel -= h - 1;
                    if sel < 0 {
                        sel = 0;
                    }
                    top = sel;
                    Reply::new(Some(WidgetAction::Select(sel as usize)), Feedback::Moved)
                } else {
                    Reply::new(None, Feedback::Refused)
                }
            }
            UiInput::Nav(Nav::PageDown) => {
                if sel < n - 1 {
                    sel += h - 1;
                    if sel > n - 1 {
                        sel = n - 1;
                    }
                    top = sel - (h - 1);
                    if top < 0 {
                        top = 0;
                    }
                    Reply::new(Some(WidgetAction::Select(sel as usize)), Feedback::Moved)
                } else {
                    Reply::new(None, Feedback::Refused)
                }
            }
            UiInput::Wheel(notches) if notches > 0 => {
                if top > 0 {
                    let scroll = if h < 6 { 1 } else { 3 };
                    top -= scroll;
                    if top < 0 {
                        top = 0;
                    }
                    Reply::new(Some(WidgetAction::Scroll(top as usize)), Feedback::Silent)
                } else {
                    Reply::new(None, Feedback::Refused)
                }
            }
            UiInput::Wheel(notches) if notches < 0 => {
                if top < n - h {
                    let scroll = if h < 6 { 1 } else { 3 };
                    top += scroll;
                    if top > n - h {
                        top = n - h;
                    }
                    Reply::new(Some(WidgetAction::Scroll(top as usize)), Feedback::Silent)
                } else {
                    Reply::new(None, Feedback::Refused)
                }
            }
            UiInput::Nav(Nav::Up) => {
                if sel == 0 || n == 0 {
                    Reply::new(None, Feedback::Refused)
                } else {
                    sel -= 1;
                    if sel < top {
                        top -= 1;
                    }
                    Reply::new(Some(WidgetAction::Select(sel as usize)), Feedback::Moved)
                }
            }
            UiInput::Nav(Nav::Down) => {
                if sel >= n - 1 {
                    Reply::new(None, Feedback::Refused)
                } else {
                    sel += 1;
                    if sel >= top + h {
                        top += 1;
                    }
                    Reply::new(Some(WidgetAction::Select(sel as usize)), Feedback::Moved)
                }
            }
            // Single column: left/right are the stock null sound.
            UiInput::Nav(Nav::Left | Nav::Right) => Reply::new(None, Feedback::Silent),
            _ => return Reply::UNHANDLED,
        };
        self.selected = sel.max(0) as usize;
        self.top = top.max(0) as usize;
        reply
    }

    /// The item row at virtual `pos` in a list drawn in `rect` with rows
    /// `row_height` tall from `top`; `None` outside the rect or past
    /// `count`.
    pub fn row_at(
        &self,
        rect: Rect,
        row_height: f32,
        count: usize,
        pos: [f32; 2],
    ) -> Option<usize> {
        if row_height.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) || !rect.contains(pos)
        {
            return None;
        }
        // ScrollList_Key: cursory = (uis.cursory - y) / SMALLCHAR_HEIGHT
        // in integer units; here the division is floored in virtual
        // units, and the rect test is UI_CursorInRect (edges included).
        let row = self.top + ((pos[1] - rect.y) / row_height) as usize;
        if row < count { Some(row) } else { None }
    }

    /// The rows to draw.
    pub fn visible(&self, count: usize) -> Range<usize> {
        let start = self.top.min(count);
        start
            ..start
                .saturating_add(self.visible_rows)
                .min(count)
                .max(start)
    }

    /// Clamps selection and top after the item count changed, keeping
    /// the selection in view.
    pub fn repair(&mut self, count: usize) {
        if count == 0 {
            self.selected = 0;
            self.top = 0;
            return;
        }
        self.selected = self.selected.min(count - 1);
        self.top = self.top.min(count.saturating_sub(self.visible_rows));
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.visible_rows > 0 && self.selected >= self.top + self.visible_rows {
            self.top = self.selected + 1 - self.visible_rows;
        }
    }
}
