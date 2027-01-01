//! Decoded widget input.
//!
//! `contracts::KeyEvent` carries stock key numbers, uninterpreted.
//! Widgets never see them: the game decodes each event once into a
//! [`UiInput`], with [`decode_stock`] (the stock numbering, transcribed
//! from `engine/code/client/keycodes.h`) or a mapping of its own, and
//! may remap before stepping (a gamepad button to [`Nav::Accept`], say).
//! The decoded set is what the stock widgets in
//! `engine/code/q3_ui/ui_qmenu.c` and `ui_mfield.c` react to.
//!
//! Stock delivers typed characters as a second key event with
//! `K_CHAR_FLAG` (1024) or'ed in (`CL_KeyEvent`/`CL_CharEvent` in
//! `engine/code/client/cl_keys.c`); [`decode_stock`] turns those into
//! [`UiInput::Char`], control characters included (ctrl-h is 8), and
//! the key-down of a printable key into [`UiInput::Key`].

use contracts::KeyEvent;

/// Focus and editing navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Next item (stock `K_TAB`, moves like down).
    Next,
    /// Enter, keypad enter, and the stock activate buttons `K_JOY1`
    /// to `K_JOY4` and `K_AUX1` to `K_AUX16`. Widgets cannot tell an
    /// auxiliary button from enter, so where stock treats them
    /// differently (a toggle flips only on enter, a text field's
    /// enter-to-tab rewrite leaves auxiliary buttons out) the widget
    /// docs name the generalization.
    Accept,
    /// Escape (stock also pops on `K_MOUSE2`; that is the game's call,
    /// see [`PointerButton::Secondary`]).
    Cancel,
    Insert,
    Delete,
    /// The key-down half of a stock backspace press. The delete is
    /// the ctrl-h character that follows it ([`UiInput::Char`]`(8)`);
    /// text fields ignore this, as stock `MField_KeyDownEvent` does.
    Backspace,
}

/// A pointer button press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

/// Held modifiers when the input arrived (the game reads them from
/// `Input::is_down`; the text field needs ctrl and shift).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
}

/// One decoded input for the widget steppers. Only presses: releases
/// are not widget input (stock `UI_KeyEvent` ignores `down == false`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiInput {
    Nav(Nav),
    /// A typed character (stock char event), control characters
    /// included.
    Char(u8),
    /// The key-down of a printable key, lowercased ASCII (stock key
    /// numbers below 128); text fields ignore it and use [`Self::Char`],
    /// but ctrl-a/ctrl-e arrive this way too.
    Key(u8),
    Press(PointerButton),
    /// Wheel notches: positive up (stock `K_MWHEELUP`), negative down.
    Wheel(i8),
}

/// Decodes a stock key event. `None` for releases and for keys no
/// widget reacts to (function keys, modifiers themselves, joystick
/// buttons past `K_JOY4`). `K_MOUSE1` to `K_MOUSE3` are
/// [`UiInput::Press`], `K_MWHEELUP`/`K_MWHEELDOWN` are
/// [`UiInput::Wheel`] of plus and minus one.
pub fn decode_stock(event: KeyEvent) -> Option<UiInput> {
    if !event.down || event.key < 0 {
        return None;
    }
    // K_CHAR_FLAG (1024): a typed character, control codes included.
    if event.key & 1024 != 0 {
        return Some(UiInput::Char((event.key & !1024) as u8));
    }
    // Numbering transcribed from keycodes.h (see the module docs).
    let nav = match event.key {
        132 | 161 => Some(Nav::Up),       // K_UPARROW, K_KP_UPARROW
        133 | 167 => Some(Nav::Down),     // K_DOWNARROW, K_KP_DOWNARROW
        134 | 163 => Some(Nav::Left),     // K_LEFTARROW, K_KP_LEFTARROW
        135 | 165 => Some(Nav::Right),    // K_RIGHTARROW, K_KP_RIGHTARROW
        143 | 160 => Some(Nav::Home),     // K_HOME, K_KP_HOME
        144 | 166 => Some(Nav::End),      // K_END, K_KP_END
        142 | 162 => Some(Nav::PageUp),   // K_PGUP, K_KP_PGUP
        141 | 168 => Some(Nav::PageDown), // K_PGDN, K_KP_PGDN
        9 => Some(Nav::Next),             // K_TAB
        // K_ENTER, K_KP_ENTER, K_JOY1..K_JOY4, K_AUX1..K_AUX16: the
        // activate arms of Menu_DefaultKey.
        13 | 169 | 185..=188 | 217..=232 => Some(Nav::Accept),
        27 => Some(Nav::Cancel),        // K_ESCAPE
        139 | 170 => Some(Nav::Insert), // K_INS, K_KP_INS
        140 | 171 => Some(Nav::Delete), // K_DEL, K_KP_DEL
        127 => Some(Nav::Backspace),    // K_BACKSPACE
        _ => None,
    };
    if let Some(nav) = nav {
        return Some(UiInput::Nav(nav));
    }
    match event.key {
        178 => Some(UiInput::Press(PointerButton::Primary)), // K_MOUSE1
        179 => Some(UiInput::Press(PointerButton::Secondary)), // K_MOUSE2
        180 => Some(UiInput::Press(PointerButton::Middle)),  // K_MOUSE3
        184 => Some(UiInput::Wheel(1)),                      // K_MWHEELUP
        183 => Some(UiInput::Wheel(-1)),                     // K_MWHEELDOWN
        // Normal keys arrive as lowercased ASCII; fold capitals anyway
        // so a shifted letter still names the same key to a field.
        32..=126 => Some(UiInput::Key((event.key as u8).to_ascii_lowercase())),
        _ => None,
    }
}
