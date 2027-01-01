//! Typed replies and the stateless widget steppers: buttons, toggles,
//! sliders and cycle (spin/combo) selectors.
//!
//! A stepper takes the game's value by `&mut`, one [`UiInput`], and
//! whether the pointer is over the widget, and answers a [`Reply`]. It
//! calls nothing on the host: the game turns actions into screen
//! changes, commands and cvar writes, and [`Feedback`] into sounds (or
//! none). [`Feedback::Unhandled`] means the input is not the widget's,
//! so the game routes it on to focus navigation, as stock
//! `Menu_DefaultKey` falls through when a widget returns no sound.
//!
//! C is the spec: `RadioButton_Key`, `Slider_Key` and `SpinControl_Key`
//! in `engine/code/q3_ui/ui_qmenu.c`, and `Menu_ActivateItem` for
//! buttons. Stock sounds map to feedback: `menu_move_sound` is
//! [`Feedback::Moved`], `menu_buzz_sound` [`Feedback::Refused`],
//! `menu_null_sound` [`Feedback::Silent`], `menu_out_sound`
//! [`Feedback::Out`], no sound [`Feedback::Unhandled`].
//!
//! Not kept: stock routes a primary press to the focused widget
//! wherever the pointer is, so a click on empty space cycles a focused
//! spin control or jumps a focused slider; here a press acts only when
//! `hovered`.

use crate::canvas::Rect;
use crate::input::UiInput;

/// The sound-shaped hint a reply carries; the game picks the sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Feedback {
    /// Not this widget's input; route it on.
    #[default]
    Unhandled,
    /// Handled, nothing to hear (stock `menu_null_sound`).
    Silent,
    /// Value or focus moved (stock `menu_move_sound`).
    Moved,
    /// At a limit, refused (stock `menu_buzz_sound`).
    Refused,
    /// Backing out (stock `menu_out_sound`).
    Out,
}

/// What happened, for the game to act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidgetAction {
    /// A button or item was activated.
    Activate,
    /// A toggle's new value.
    Toggle(bool),
    /// A slider's new value.
    Value(f32),
    /// A cycle selector's new index.
    Cycle(usize),
    /// Focus moved to this item.
    Focus(usize),
    /// A list's selection moved to this row.
    Select(usize),
    /// A list scrolled without moving the selection; new top row.
    Scroll(usize),
    /// A text field's contents or cursor changed.
    Edit,
    /// Accept in a text field: submit, or move on (stock moves to the
    /// next item); the game decides.
    Submit,
    /// The field wants the clipboard (shift-insert, ctrl-v); the game
    /// reads it from the host and calls `TextFieldState::paste`.
    PasteRequested,
    /// Cancel: the game pops its screen (stock `UI_PopMenu`).
    Cancel,
}

/// A stepper's answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reply {
    pub action: Option<WidgetAction>,
    pub feedback: Feedback,
}

impl Reply {
    pub const UNHANDLED: Reply = Reply {
        action: None,
        feedback: Feedback::Unhandled,
    };

    pub const fn new(action: Option<WidgetAction>, feedback: Feedback) -> Self {
        Self { action, feedback }
    }

    /// Whether the input was consumed.
    pub fn handled(&self) -> bool {
        !matches!(self.feedback, Feedback::Unhandled)
    }
}

/// A push button: accept, or a primary or middle press while hovered
/// (stock `K_MOUSE1`/`K_MOUSE3`), replies `Activate` with `Moved`
/// (stock `Menu_ActivateItem` on a non-silent item).
pub fn step_button(input: UiInput, hovered: bool) -> Reply {
    let _ = (input, hovered);
    todo!("fill: Menu_DefaultKey activation arms")
}

/// A toggle or checkbox (stock `RadioButton_Key`): accept, left, right,
/// or a primary press while hovered, flips `value` and replies
/// `Toggle(new)` with `Moved`.
pub fn step_toggle(value: &mut bool, input: UiInput, hovered: bool) -> Reply {
    let _ = (value, input, hovered);
    todo!("fill: transcribe RadioButton_Key")
}

/// A slider's range. Keyboard steps by `step`; the pointer sets any
/// value in `[min, max]` unsnapped, as stock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderSpec {
    pub min: f32,
    pub max: f32,
    /// Keyboard increment (stock: 1).
    pub step: f32,
    /// The track, in virtual units: a press at `x` maps `(x - track.x) /
    /// track.w` onto the range, clamped.
    pub track: Rect,
}

/// A slider (stock `Slider_Key`): left and right step by `spec.step`
/// and refuse at the ends (`Refused`, value unchanged); a primary press
/// while hovered at virtual `pointer_x` sets the value from the track,
/// `Moved` when it changed and `Silent` when not. Replies `Value(new)`
/// when the value changed. A NaN `value` is first clamped to `min`.
///
/// Not kept: a stock press that leaves the value unchanged returns no
/// sound from `Slider_Key`, so `Menu_DefaultKey` falls through to
/// `Menu_ActivateItem` (callback and move sound); here it is `Silent`
/// with no action. Accept is unhandled, so the game can activate the
/// slider through [`crate::FocusState::activates`] as stock does.
pub fn step_slider(
    value: &mut f32,
    spec: &SliderSpec,
    input: UiInput,
    hovered: bool,
    pointer_x: f32,
) -> Reply {
    let _ = (value, spec, input, hovered, pointer_x);
    todo!("fill: transcribe Slider_Key, track fraction generalizing the SLIDER_RANGE arithmetic")
}

/// A cycle (spin or combo) selector over `count` choices (stock
/// `SpinControl_Key`): right or a primary press while hovered moves to
/// the next with wrap, left to the previous with wrap; `Cycle(new)` with
/// `Moved`. With `count` 0 nothing moves and the input is unhandled; an
/// out-of-range `index` is first reduced modulo `count`.
pub fn step_cycle(index: &mut usize, count: usize, input: UiInput, hovered: bool) -> Reply {
    let _ = (index, count, input, hovered);
    todo!("fill: transcribe SpinControl_Key")
}
