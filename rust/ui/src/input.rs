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
    /// to `K_JOY4` and `K_AUX1` to `K_AUX16`.
    Accept,
    /// Escape (stock also pops on `K_MOUSE2`; that is the game's call,
    /// see [`PointerButton::Secondary`]).
    Cancel,
    Insert,
    Delete,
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
    let _ = event;
    todo!("fill: transcribe keycodes.h numbering; K_CHAR_FLAG -> Char; down only")
}
