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
//! [`crate::WidgetAction::Submit`] (stock rewrites it into tab, and
//! stock's enter-to-tab rewrite leaves the auxiliary buttons out, so
//! an auxiliary-button accept submitting here is a generalization of
//! [`crate::Nav::Accept`]). Up, down and tab are unhandled, for focus
//! routing, as stock.
//!
//! Backspace is the character, not the key: the stock host sends one
//! press as two events, key-down 127 ([`crate::Nav::Backspace`]) and a
//! ctrl-h character ([`crate::UiInput::Char`]`(8)`), and stock
//! `MField_KeyDownEvent` ignores the key-down and lets the character
//! delete. The field does the same, so one press deletes one
//! character; a game with its own key mapping must send `Char(8)`,
//! not `Nav::Backspace`, to delete.

use alloc::vec::Vec;

use crate::input::{Modifiers, Nav, UiInput};
use crate::widget::Reply;
use crate::widget::{Feedback, WidgetAction};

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
        self.normalize();
        // MenuField_Key routing: accept submits (stock rewrites it to
        // tab), up/down/tab fall through to focus routing, char events
        // go through the filter into MField_CharEvent, the rest to
        // MField_KeyDownEvent.
        match input {
            UiInput::Nav(Nav::Accept) => Reply::new(Some(WidgetAction::Submit), Feedback::Moved),
            UiInput::Nav(Nav::Up | Nav::Down | Nav::Next) => Reply::UNHANDLED,
            UiInput::Char(ch) => self.char_event(ch, true),
            UiInput::Nav(Nav::Insert) if mods.shift => {
                Reply::new(Some(WidgetAction::PasteRequested), Feedback::Silent)
            }
            UiInput::Nav(Nav::Insert) => {
                self.overstrike = !self.overstrike;
                Reply::new(None, Feedback::Silent)
            }
            UiInput::Nav(Nav::Delete) => {
                if self.cursor < self.buf.len() {
                    self.buf.remove(self.cursor);
                    Reply::new(Some(WidgetAction::Edit), Feedback::Silent)
                } else {
                    Reply::new(None, Feedback::Silent)
                }
            }
            UiInput::Nav(Nav::Right) => {
                let before = (self.cursor, self.scroll);
                if self.cursor < self.buf.len() {
                    self.cursor += 1;
                }
                if self.cursor >= self.scroll.saturating_add(self.width_chars)
                    && self.cursor <= self.buf.len()
                {
                    self.scroll = self.scroll.saturating_add(1);
                }
                edit_if_changed(self, before)
            }
            UiInput::Nav(Nav::Left) => {
                let before = (self.cursor, self.scroll);
                if self.cursor > 0 {
                    self.cursor -= 1;
                }
                if self.cursor < self.scroll {
                    self.scroll -= 1;
                }
                edit_if_changed(self, before)
            }
            UiInput::Nav(Nav::Home) => {
                let before = (self.cursor, self.scroll);
                self.cursor = 0;
                self.scroll = 0;
                edit_if_changed(self, before)
            }
            UiInput::Nav(Nav::End) => {
                let before = (self.cursor, self.scroll);
                self.end();
                edit_if_changed(self, before)
            }
            // Nav::Backspace is the key-down half of the stock
            // two-event press; it falls through unhandled and the
            // Char(8) half deletes (module docs).
            // MField_KeyDownEvent's ctrl-a/ctrl-e key forms.
            UiInput::Key(b'a') if mods.ctrl => {
                let before = (self.cursor, self.scroll);
                self.cursor = 0;
                self.scroll = 0;
                edit_if_changed(self, before)
            }
            UiInput::Key(b'e') if mods.ctrl => {
                let before = (self.cursor, self.scroll);
                self.end();
                edit_if_changed(self, before)
            }
            _ => Reply::UNHANDLED,
        }
    }

    fn normalize(&mut self) {
        if let Some(nul) = self.buf.iter().position(|&b| b == 0) {
            self.buf.truncate(nul);
        }
        self.cursor = self.cursor.min(self.buf.len());
    }

    fn end(&mut self) {
        self.cursor = self.buf.len();
        self.scroll = (self.buf.len() + 1).saturating_sub(self.width_chars);
        // Stock: scroll = len - width + 1, clamped below at 0. The
        // saturating form above is that for width >= 1; width 0 keeps
        // scroll = len + 1 as the C arithmetic does.
        if self.width_chars == 0 {
            self.scroll = self.buf.len() + 1;
        }
    }

    /// MField_CharEvent, with MenuField_Key's filter applied first
    /// when `filtered`. Returns the reply; paste reuses it.
    fn char_event(&mut self, ch: u8, filtered: bool) -> Reply {
        let mut ch = ch;
        if filtered {
            match self.filter {
                CharFilter::Upper if ch.is_ascii_lowercase() => ch -= b'a' - b'A',
                CharFilter::Lower if ch.is_ascii_uppercase() => ch += b'a' - b'A',
                CharFilter::NumbersOnly if ch.is_ascii_alphabetic() => {
                    return Reply::new(None, Feedback::Refused);
                }
                _ => {}
            }
        }
        match ch {
            22 => return Reply::new(Some(WidgetAction::PasteRequested), Feedback::Silent),
            3 => {
                let changed = !self.buf.is_empty() || self.cursor != 0 || self.scroll != 0;
                self.clear();
                return if changed {
                    Reply::new(Some(WidgetAction::Edit), Feedback::Silent)
                } else {
                    Reply::new(None, Feedback::Silent)
                };
            }
            8 => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.buf.remove(self.cursor);
                    if self.cursor < self.scroll {
                        self.scroll -= 1;
                    }
                    return Reply::new(Some(WidgetAction::Edit), Feedback::Silent);
                }
                return Reply::new(None, Feedback::Silent);
            }
            1 => {
                let before = (self.cursor, self.scroll);
                self.cursor = 0;
                self.scroll = 0;
                return edit_if_changed(self, before);
            }
            5 => {
                let before = (self.cursor, self.scroll);
                self.end();
                return edit_if_changed(self, before);
            }
            _ if ch < 32 => return Reply::new(None, Feedback::Silent),
            _ => {}
        }
        // Capacity: MAX_EDIT_LINE - 1 when max_len is 0, else max_len
        // as stock maxchars, cursor hold included.
        let cap = if self.max_len == 0 { 255 } else { self.max_len };
        if self.overstrike {
            if self.cursor >= cap {
                return Reply::new(None, Feedback::Silent);
            }
            if self.cursor == self.buf.len() {
                self.buf.push(ch);
            } else {
                self.buf[self.cursor] = ch;
            }
        } else {
            if self.buf.len() >= cap {
                return Reply::new(None, Feedback::Silent);
            }
            self.buf.insert(self.cursor, ch);
        }
        if self.max_len == 0 || self.cursor + 1 < cap {
            self.cursor += 1;
        }
        if self.cursor >= self.width_chars {
            self.scroll = self.scroll.saturating_add(1);
        }
        Reply::new(Some(WidgetAction::Edit), Feedback::Silent)
    }

    /// Inserts `bytes` at the cursor as typed characters (stock
    /// `MField_Paste` feeds `MField_CharEvent` one byte at a time,
    /// bypassing the character filter). Every byte is fed: a printable
    /// byte refused at capacity does not stop later bytes, so control
    /// bytes after it (ctrl-c, ctrl-h, ctrl-a, ctrl-e) still apply, as
    /// stock. A ctrl-v byte inside the paste does not recurse: it
    /// stops the paste and, when nothing edited yet, answers
    /// [`WidgetAction::PasteRequested`] again. The game must not honor
    /// a `PasteRequested` that came from `paste` itself, only one from
    /// [`Self::step`], or a clipboard starting with ctrl-v would ask
    /// forever.
    pub fn paste(&mut self, bytes: &[u8]) -> Reply {
        self.normalize();
        let mut edited = false;
        for &byte in bytes {
            if byte == 0 {
                break;
            }
            let reply = self.char_event(byte, false);
            if reply.action == Some(WidgetAction::PasteRequested) {
                return if edited {
                    Reply::new(Some(WidgetAction::Edit), Feedback::Silent)
                } else {
                    reply
                };
            }
            if reply.action == Some(WidgetAction::Edit) {
                edited = true;
            }
        }
        if edited {
            Reply::new(Some(WidgetAction::Edit), Feedback::Silent)
        } else {
            Reply::new(None, Feedback::Silent)
        }
    }

    /// Empties the field (stock `MField_Clear`).
    pub fn clear(&mut self) {
        self.buf.clear();
        self.cursor = 0;
        self.scroll = 0;
    }

    /// The visible slice `buf[scroll..scroll + width_chars]`, clamped.
    pub fn visible(&self) -> &[u8] {
        let start = self.scroll.min(self.buf.len());
        let end = start.saturating_add(self.width_chars).min(self.buf.len());
        &self.buf[start..end]
    }
}

fn edit_if_changed(field: &TextFieldState, before: (usize, usize)) -> Reply {
    if (field.cursor, field.scroll) != before {
        Reply::new(Some(WidgetAction::Edit), Feedback::Silent)
    } else {
        Reply::new(None, Feedback::Silent)
    }
}
