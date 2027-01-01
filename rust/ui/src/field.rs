//! Single-line text editing.
//!
//! C is the spec: `MField_KeyDownEvent`, `MField_CharEvent`,
//! `MField_Clear` and `MenuField_Key` in `engine/code/q3_ui/ui_mfield.c`:
//! cursor and horizontal scroll in characters, insert and overstrike,
//! `maxchars`, the ctrl-a/ctrl-e/ctrl-h/ctrl-c/ctrl-v control
//! characters, home/end/delete/arrows with their keypad twins, the
//! uppercase/lowercase/numbers-only filters, and the scroll arithmetic
//! that keeps the cursor inside `width_chars`, quirks included (stock
//! end sets `scroll = len - width + 1`; stock `maxchars` holds the
//! cursor on the last cell when full). `MAX_EDIT_LINE` (256) is the
//! stock bound when `max_len` is 0.
//!
//! Differences, by design: overstrike is the field's own flag (stock
//! reads the host's global `trap_Key_GetOverstrikeMode`); paste is
//! [`crate::WidgetAction::PasteRequested`] and [`TextFieldState::paste`] (stock
//! reads the clipboard trap itself); accept replies
//! [`crate::WidgetAction::Submit`] (stock rewrites it into tab). Up, down and
//! tab are unhandled, for focus routing, as stock.

use alloc::vec::Vec;

use crate::input::{Modifiers, UiInput};
use crate::widget::Reply;

/// Which typed characters the field takes (stock `QMF_UPPERCASE`,
/// `QMF_LOWERCASE`, `QMF_NUMBERSONLY`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharFilter {
    #[default]
    Any,
    /// Lowercase letters are raised.
    Upper,
    /// Uppercase letters are lowered.
    Lower,
    /// Letters are refused with `Refused`.
    NumbersOnly,
}

/// A text field's state. Game-owned; survives across frames and, in
/// the shell, across sessions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextFieldState {
    /// The text, no NUL.
    pub buf: Vec<u8>,
    /// Cursor byte index, `0..=buf.len()`.
    pub cursor: usize,
    /// First visible character.
    pub scroll: usize,
    /// Most bytes the field holds; 0 is the stock `MAX_EDIT_LINE - 1`.
    pub max_len: usize,
    /// Visible width in characters (stock `widthInChars`).
    pub width_chars: usize,
    /// Typing replaces instead of inserting.
    pub overstrike: bool,
    pub filter: CharFilter,
}

impl TextFieldState {
    pub fn new(max_len: usize, width_chars: usize) -> Self {
        Self {
            max_len,
            width_chars,
            ..Self::default()
        }
    }

    /// One input. `mods` are the held modifiers (shift for
    /// shift-insert paste, ctrl for the ctrl-a/ctrl-e key forms).
    pub fn step(&mut self, input: UiInput, mods: Modifiers) -> Reply {
        let _ = (input, mods);
        todo!("fill: MenuField_Key routing, MField_KeyDownEvent, MField_CharEvent")
    }

    /// Inserts `bytes` at the cursor as typed characters, stopping at
    /// the first byte the field refuses or at `max_len` (stock
    /// `MField_Paste` feeds `MField_CharEvent` one byte at a time).
    pub fn paste(&mut self, bytes: &[u8]) -> Reply {
        let _ = bytes;
        todo!("fill: MField_Paste through the char path")
    }

    /// Empties the field (stock `MField_Clear`).
    pub fn clear(&mut self) {
        self.buf.clear();
        self.cursor = 0;
        self.scroll = 0;
    }

    /// The visible slice `buf[scroll..scroll + width_chars]`, clamped.
    pub fn visible(&self) -> &[u8] {
        todo!("fill: clamp scroll and width to buf")
    }
}
