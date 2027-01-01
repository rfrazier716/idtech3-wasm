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
use crate::input::UiInput;
use crate::widget::Reply;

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
        let _ = (count, input, hovered_row);
        todo!("fill: transcribe ScrollList_Key, columns == 1")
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
        let _ = (rect, row_height, count, pos);
        todo!("fill: ScrollList_Key K_MOUSE1 index arithmetic")
    }

    /// The rows to draw.
    pub fn visible(&self, count: usize) -> Range<usize> {
        let _ = count;
        todo!("fill: top..min(top + visible_rows, count)")
    }

    /// Clamps selection and top after the item count changed, keeping
    /// the selection in view.
    pub fn repair(&mut self, count: usize) {
        let _ = count;
        todo!("fill: clamp, then scroll selection into view")
    }
}
