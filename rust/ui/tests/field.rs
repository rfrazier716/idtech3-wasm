//! The text field.
//!
//! Oracle: `oracle_mfield` transcribes `MField_KeyDownEvent`,
//! `MField_CharEvent`, `MField_Clear` and `MenuField_Key` in
//! `engine/code/q3_ui/ui_mfield.c` over a C-shaped buffer (NUL
//! terminated, `MAX_EDIT_LINE` 256), with overstrike and the clipboard
//! as test-side values standing in for the traps. State (buffer,
//! cursor, scroll) is compared after every input; replies are the
//! crate's typed layer over stock's sound-or-nothing.

mod common;

use ui::{
    CharFilter, Feedback, Modifiers, Nav, Reply, TextFieldState, UiInput, WidgetAction,
    decode_stock,
};

const MAX_EDIT_LINE: usize = 256;

/// mfield_t plus the trap-side state.
struct OracleField {
    buffer: [u8; MAX_EDIT_LINE],
    cursor: i32,
    scroll: i32,
    width_in_chars: i32,
    maxchars: i32,
    overstrike: bool,
    filter: CharFilter,
    clipboard: Vec<u8>,
}

impl OracleField {
    fn new(width: i32, maxchars: i32, filter: CharFilter) -> Self {
        Self {
            buffer: [0; MAX_EDIT_LINE],
            cursor: 0,
            scroll: 0,
            width_in_chars: width,
            maxchars,
            overstrike: false,
            filter,
            clipboard: Vec::new(),
        }
    }
    fn len(&self) -> i32 {
        self.buffer.iter().position(|&b| b == 0).unwrap() as i32
    }
    fn text(&self) -> &[u8] {
        &self.buffer[..self.len() as usize]
    }
    fn clear(&mut self) {
        self.buffer[0] = 0;
        self.cursor = 0;
        self.scroll = 0;
    }
    fn paste(&mut self) {
        // MField_Paste: clipboard into a 64-byte buffer, fed as typed.
        let mut paste_buffer = [0u8; 64];
        let n = self.clipboard.len().min(63);
        paste_buffer[..n].copy_from_slice(&self.clipboard[..n]);
        let paste_len = paste_buffer.iter().position(|&b| b == 0).unwrap();
        for &ch in paste_buffer.iter().take(paste_len) {
            self.char_event(ch as i32);
        }
    }
    fn key_down(&mut self, key: i32, shift: bool, ctrl: bool) {
        // MField_KeyDownEvent. Key numbers from keycodes.h.
        if (key == 139 || key == 170) && shift {
            self.paste();
            return;
        }
        let len = self.len();
        if key == 140 || key == 171 {
            if self.cursor < len {
                self.buffer.copy_within(
                    (self.cursor + 1) as usize..=len as usize,
                    self.cursor as usize,
                );
            }
            return;
        }
        if key == 135 || key == 165 {
            if self.cursor < len {
                self.cursor += 1;
            }
            if self.cursor >= self.scroll + self.width_in_chars && self.cursor <= len {
                self.scroll += 1;
            }
            return;
        }
        if key == 134 || key == 163 {
            if self.cursor > 0 {
                self.cursor -= 1;
            }
            if self.cursor < self.scroll {
                self.scroll -= 1;
            }
            return;
        }
        if key == 143 || key == 160 || ((key as u8).eq_ignore_ascii_case(&b'a') && ctrl) {
            self.cursor = 0;
            self.scroll = 0;
            return;
        }
        if key == 144 || key == 166 || ((key as u8).eq_ignore_ascii_case(&b'e') && ctrl) {
            self.cursor = len;
            self.scroll = len - self.width_in_chars + 1;
            if self.scroll < 0 {
                self.scroll = 0;
            }
            return;
        }
        if key == 139 || key == 170 {
            self.overstrike = !self.overstrike;
        }
    }
    fn char_event(&mut self, ch: i32) {
        // MField_CharEvent.
        if ch == 22 {
            self.paste();
            return;
        }
        if ch == 3 {
            self.clear();
            return;
        }
        let len = self.len();
        if ch == 8 {
            if self.cursor > 0 {
                self.buffer.copy_within(
                    self.cursor as usize..=len as usize,
                    (self.cursor - 1) as usize,
                );
                self.cursor -= 1;
                if self.cursor < self.scroll {
                    self.scroll -= 1;
                }
            }
            return;
        }
        if ch == 1 {
            self.cursor = 0;
            self.scroll = 0;
            return;
        }
        if ch == 5 {
            self.cursor = len;
            self.scroll = self.cursor - self.width_in_chars + 1;
            if self.scroll < 0 {
                self.scroll = 0;
            }
            return;
        }
        if ch < 32 {
            return;
        }
        if self.overstrike {
            if self.cursor == MAX_EDIT_LINE as i32 - 1
                || (self.maxchars != 0 && self.cursor >= self.maxchars)
            {
                return;
            }
        } else {
            if len == MAX_EDIT_LINE as i32 - 1 || (self.maxchars != 0 && len >= self.maxchars) {
                return;
            }
            self.buffer.copy_within(
                self.cursor as usize..=len as usize,
                (self.cursor + 1) as usize,
            );
        }
        self.buffer[self.cursor as usize] = ch as u8;
        if self.maxchars == 0 || self.cursor < self.maxchars - 1 {
            self.cursor += 1;
        }
        if self.cursor >= self.width_in_chars {
            self.scroll += 1;
        }
        if self.cursor == len + 1 {
            self.buffer[self.cursor as usize] = 0;
        }
    }
    /// MenuField_Key. Returns the sound (buzz for numbers-only).
    fn menu_key(&mut self, key: i32, shift: bool, ctrl: bool) -> i32 {
        match key {
            169 | 13 | 185..=188 => 0, // enter/joy rewrites to tab
            9 | 167 | 133 | 161 | 132 => 0,
            _ => {
                if key & 1024 != 0 {
                    let mut keycode = key & !1024;
                    match self.filter {
                        CharFilter::Upper if (keycode as u8).is_ascii_lowercase() => {
                            keycode -= (b'a' - b'A') as i32
                        }
                        CharFilter::Lower if (keycode as u8).is_ascii_uppercase() => {
                            keycode += (b'a' - b'A') as i32
                        }
                        CharFilter::NumbersOnly if (keycode as u8).is_ascii_alphabetic() => {
                            return 2;
                        }
                        _ => {}
                    }
                    self.char_event(keycode);
                } else {
                    self.key_down(key, shift, ctrl);
                }
                0
            }
        }
    }
}

fn assert_same(field: &TextFieldState, oracle: &OracleField, context: &str) {
    assert_eq!(field.buf.as_slice(), oracle.text(), "{context} buf");
    assert_eq!(field.cursor, oracle.cursor as usize, "{context} cursor");
    assert_eq!(field.scroll, oracle.scroll as usize, "{context} scroll");
    assert_eq!(field.overstrike, oracle.overstrike, "{context} overstrike");
}

#[test]
fn seeded_streams_match_mfield() {
    let mut state = 0xf1e1d_u64;
    for (width, maxchars, filter) in [
        (10usize, 0usize, CharFilter::Any),
        (5, 12, CharFilter::Any),
        (20, 8, CharFilter::Upper),
        (3, 0, CharFilter::NumbersOnly),
        (1, 4, CharFilter::Lower),
        (16, 30, CharFilter::Any),
    ] {
        let mut field = TextFieldState::new(maxchars, width);
        field.filter = filter;
        let mut oracle = OracleField::new(width as i32, maxchars as i32, filter);
        oracle.clipboard = b"Paste42!".to_vec();
        for step in 0..4000 {
            let r = common::lcg(&mut state);
            // Stock key numbers: char events, editing keys, ctrl forms.
            let (key, shift, ctrl) = match r % 16 {
                0 => (134, false, false),
                1 => (135, false, false),
                2 => (143, false, false),
                3 => (144, false, false),
                4 => (140, false, false),
                5 => (139, r % 32 == 5, false),
                6 => (b'a' as i32, false, true),
                7 => (b'e' as i32, false, true),
                8 => ((1 + (r >> 8) % 26) as i32 | 1024, false, false),
                _ => ((32 + (r >> 8) % 95) as i32 | 1024, false, false),
            };
            let sound = oracle.menu_key(key, shift, ctrl);
            let mods = Modifiers { shift, ctrl };
            let reply = match decode_stock(common::press(key)) {
                Some(input) => {
                    let reply = field.step(input, mods);
                    if reply.action == Some(WidgetAction::PasteRequested) {
                        field.paste(b"Paste42!");
                    }
                    reply
                }
                None => Reply::UNHANDLED,
            };
            if sound == 2 {
                assert_eq!(reply.feedback, Feedback::Refused, "step {step}");
            }
            assert_same(
                &field,
                &oracle,
                &format!("w{width} m{maxchars} step {step} key {key}"),
            );
        }
    }
}

#[test]
fn end_scroll_quirk_kept() {
    let mut field = TextFieldState::new(0, 10);
    field.paste(b"0123456789abcdefghij");
    field.step(UiInput::Nav(Nav::Home), Modifiers::default());
    field.step(UiInput::Nav(Nav::End), Modifiers::default());
    assert_eq!(field.cursor, 20);
    assert_eq!(field.scroll, 20 - 10 + 1, "stock len - width + 1");
}

#[test]
fn maxchars_holds_cursor_on_last_cell() {
    let mut field = TextFieldState::new(5, 10);
    for ch in b"abcde" {
        field.step(UiInput::Char(*ch), Modifiers::default());
    }
    assert_eq!(field.buf, b"abcde");
    assert_eq!(field.cursor, 4, "held on the last cell");
    // Insert into a full field refuses; overstrike replaces the held cell.
    let reply = field.step(UiInput::Char(b'x'), Modifiers::default());
    assert_eq!(field.buf, b"abcde");
    assert_eq!(reply.action, None);
    field.overstrike = true;
    field.step(UiInput::Char(b'x'), Modifiers::default());
    assert_eq!(field.buf, b"abcdx");
    assert_eq!(field.cursor, 4);
}

#[test]
fn control_chars() {
    let mut field = TextFieldState::new(0, 10);
    field.paste(b"hello");
    let mods = Modifiers::default();
    field.step(UiInput::Char(1), mods);
    assert_eq!((field.cursor, field.scroll), (0, 0), "ctrl-a home");
    field.step(UiInput::Char(5), mods);
    assert_eq!(field.cursor, 5, "ctrl-e end");
    field.step(UiInput::Char(8), mods);
    assert_eq!(field.buf, b"hell", "ctrl-h backspace");
    let reply = field.step(UiInput::Char(22), mods);
    assert_eq!(reply.action, Some(WidgetAction::PasteRequested), "ctrl-v");
    for ch in [0u8, 2, 4, 9, 13, 27, 31] {
        let reply = field.step(UiInput::Char(ch), mods);
        assert_eq!(
            reply,
            Reply::new(None, Feedback::Silent),
            "ctrl {ch} ignored"
        );
        assert_eq!(field.buf, b"hell");
    }
    field.step(UiInput::Char(3), mods);
    assert!(field.buf.is_empty(), "ctrl-c clears");
    assert_eq!((field.cursor, field.scroll), (0, 0));
}

#[test]
fn ctrl_key_forms() {
    let mut field = TextFieldState::new(0, 10);
    field.paste(b"hello world");
    let ctrl = Modifiers {
        shift: false,
        ctrl: true,
    };
    field.step(UiInput::Key(b'a'), ctrl);
    assert_eq!(field.cursor, 0);
    field.step(UiInput::Key(b'e'), ctrl);
    assert_eq!(field.cursor, 11);
    // Without ctrl the key-down is not the field's (char event follows).
    let reply = field.step(UiInput::Key(b'a'), Modifiers::default());
    assert_eq!(reply, Reply::UNHANDLED);
    assert_eq!(field.cursor, 11);
}

#[test]
fn shift_insert_requests_paste() {
    let mut field = TextFieldState::new(0, 10);
    let reply = field.step(
        UiInput::Nav(Nav::Insert),
        Modifiers {
            shift: true,
            ctrl: false,
        },
    );
    assert_eq!(reply.action, Some(WidgetAction::PasteRequested));
    assert!(!field.overstrike);
    field.step(UiInput::Nav(Nav::Insert), Modifiers::default());
    assert!(field.overstrike);
    field.step(UiInput::Nav(Nav::Insert), Modifiers::default());
    assert!(!field.overstrike);
}

#[test]
fn paste_feeds_the_char_path() {
    // Oracle comparison: paste bytes with control characters and past
    // max_len, fed byte by byte through CharEvent. The crate stops at
    // the first capacity refusal; stock keeps refusing, same state.
    for (maxchars, bytes) in [
        (8usize, b"ab\x01cd\x08efghijkl".as_slice()),
        (0, b"hello\x02world".as_slice()),
        (5, b"0123456789".as_slice()),
    ] {
        let mut field = TextFieldState::new(maxchars, 10);
        field.filter = CharFilter::Any;
        let mut oracle = OracleField::new(10, maxchars as i32, CharFilter::Any);
        oracle.clipboard = bytes.to_vec();
        oracle.paste();
        field.paste(bytes);
        assert_same(&field, &oracle, "paste");
    }
    // Paste bypasses the filter, as MField_Paste feeds CharEvent
    // directly without MenuField_Key.
    let mut field = TextFieldState::new(0, 10);
    field.filter = CharFilter::NumbersOnly;
    field.paste(b"123a456");
    assert_eq!(field.buf, b"123a456");
}

#[test]
fn filters_match_menu_field_key() {
    let mods = Modifiers::default();
    let mut field = TextFieldState::new(0, 10);
    field.filter = CharFilter::Upper;
    for ch in b"aBc9" {
        field.step(UiInput::Char(*ch), mods);
    }
    assert_eq!(field.buf, b"ABC9");
    let mut field = TextFieldState::new(0, 10);
    field.filter = CharFilter::Lower;
    for ch in b"aBc9" {
        field.step(UiInput::Char(*ch), mods);
    }
    assert_eq!(field.buf, b"abc9");
    let mut field = TextFieldState::new(0, 10);
    field.filter = CharFilter::NumbersOnly;
    let reply = field.step(UiInput::Char(b'x'), mods);
    assert_eq!(reply, Reply::new(None, Feedback::Refused));
    assert!(field.buf.is_empty());
    field.step(UiInput::Char(b'7'), mods);
    assert_eq!(field.buf, b"7");
}

#[test]
fn accept_submits_and_navigation_falls_through() {
    let mut field = TextFieldState::new(0, 10);
    field.paste(b"name");
    let reply = field.step(UiInput::Nav(Nav::Accept), Modifiers::default());
    assert_eq!(reply.action, Some(WidgetAction::Submit));
    for nav in [Nav::Up, Nav::Down, Nav::Next] {
        assert_eq!(
            field.step(UiInput::Nav(nav), Modifiers::default()),
            Reply::UNHANDLED,
            "{nav:?}"
        );
    }
}

#[test]
fn visible_slice_clamps() {
    let mut field = TextFieldState::new(0, 5);
    field.paste(b"0123456789");
    field.scroll = 100;
    assert_eq!(field.visible(), b"");
    field.scroll = 8;
    assert_eq!(field.visible(), b"89");
    field.width_chars = 0;
    field.scroll = 0;
    assert_eq!(field.visible(), b"");
    field.width_chars = 100;
    assert_eq!(field.visible(), b"0123456789");
}

#[test]
fn backspace_two_event_stream_deletes_once() {
    // Stock host: key-down 127, then ctrl-h char event. Only the
    // character deletes (MField_KeyDownEvent ignores 127).
    let mut field = TextFieldState::new(0, 10);
    for ch in b"hello" {
        field.step(UiInput::Char(*ch), Modifiers::default());
    }
    let key_down = decode_stock(common::press(127)).unwrap();
    assert_eq!(key_down, UiInput::Nav(Nav::Backspace));
    assert_eq!(
        field.step(key_down, Modifiers::default()),
        Reply::UNHANDLED,
        "key-down half does not delete"
    );
    assert_eq!(field.buf, b"hello");
    let char_event = decode_stock(common::press(8 | 1024)).unwrap();
    assert_eq!(char_event, UiInput::Char(8));
    let reply = field.step(char_event, Modifiers::default());
    assert_eq!(reply.action, Some(WidgetAction::Edit));
    assert_eq!(field.buf, b"hell", "one press, one character");
}

#[test]
fn hostile_width_chars_does_not_overflow() {
    let mut field = TextFieldState::new(0, usize::MAX);
    field.paste(b"abc");
    field.cursor = 0;
    field.scroll = 2;
    let reply = field.step(UiInput::Nav(Nav::Right), Modifiers::default());
    assert_eq!(reply.action, Some(WidgetAction::Edit));
    assert_eq!(field.cursor, 1);
    assert_eq!(field.scroll, 2, "never-scroll width keeps scroll");
    assert_eq!(field.visible(), b"c");
}

#[test]
fn paste_control_bytes_apply_after_capacity_refusal() {
    // Stock feeds every clipboard byte to MField_CharEvent: a printable
    // byte refused at capacity does not stop later control bytes.
    let mut field = TextFieldState::new(5, 10);
    field.paste(b"abcde");
    field.cursor = 5;
    let reply = field.paste(b"z\x08y");
    assert_eq!(reply.action, Some(WidgetAction::Edit));
    assert_eq!(field.buf, b"abcdy");
}
