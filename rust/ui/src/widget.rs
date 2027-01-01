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
use crate::input::{Nav, PointerButton, UiInput};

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
    let activate = match input {
        UiInput::Nav(Nav::Accept) => true,
        UiInput::Press(PointerButton::Primary | PointerButton::Middle) => hovered,
        _ => false,
    };
    if activate {
        Reply::new(Some(WidgetAction::Activate), Feedback::Moved)
    } else {
        Reply::UNHANDLED
    }
}

/// A toggle or checkbox (stock `RadioButton_Key`): accept, left, right,
/// or a primary press while hovered, flips `value` and replies
/// `Toggle(new)` with `Moved`. Accept includes the auxiliary buttons,
/// which stock only runs the item's activate callback for without
/// flipping; that is a generalization of [`Nav::Accept`], which cannot
/// tell an auxiliary button from enter.
pub fn step_toggle(value: &mut bool, input: UiInput, hovered: bool) -> Reply {
    // RadioButton_Key: K_MOUSE1 only with mouse focus; the activate
    // buttons, enter and left/right always flip.
    let flip = match input {
        UiInput::Press(PointerButton::Primary) => hovered,
        UiInput::Nav(Nav::Accept | Nav::Left | Nav::Right) => true,
        _ => false,
    };
    if flip {
        *value = !*value;
        Reply::new(Some(WidgetAction::Toggle(*value)), Feedback::Moved)
    } else {
        Reply::UNHANDLED
    }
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
/// and refuse at the ends (`Refused`); a primary press
/// while hovered at virtual `pointer_x` sets the value from the track,
/// `Moved` when it changed and `Silent` when not. Replies `Value(new)`
/// whenever the value changed, including when a refused step or a
/// press first clamped a NaN or out-of-range `value` into range, so
/// the game is told about the rewrite rather than left with a
/// silently changed value.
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
    fn clamp(v: f32, spec: &SliderSpec) -> f32 {
        if v.is_nan() || v < spec.min {
            spec.min
        } else if v > spec.max {
            spec.max
        } else {
            v
        }
    }
    match input {
        UiInput::Nav(Nav::Left) | UiInput::Nav(Nav::Right) => {
            let before = *value;
            *value = clamp(*value, spec);
            let left = matches!(input, UiInput::Nav(Nav::Left));
            if (left && *value <= spec.min) || (!left && *value >= spec.max) {
                // Refused, but clamping may have rewritten a NaN or
                // out-of-range value; carry it so the game knows.
                let action = if *value != before {
                    Some(WidgetAction::Value(*value))
                } else {
                    None
                };
                return Reply::new(action, Feedback::Refused);
            }
            let stepped = if left {
                *value - spec.step
            } else {
                *value + spec.step
            };
            *value = clamp(stepped, spec);
            Reply::new(Some(WidgetAction::Value(*value)), Feedback::Moved)
        }
        UiInput::Press(PointerButton::Primary) if hovered => {
            // Slider_Key: (x / (SLIDER_RANGE*SMALLCHAR_WIDTH)) *
            // (maxvalue-minvalue) + minvalue, clamped; x from track start.
            let before = *value;
            let fraction = (pointer_x - spec.track.x) / spec.track.w;
            *value = clamp(fraction * (spec.max - spec.min) + spec.min, spec);
            if *value != before {
                Reply::new(Some(WidgetAction::Value(*value)), Feedback::Moved)
            } else {
                Reply::new(None, Feedback::Silent)
            }
        }
        _ => Reply::UNHANDLED,
    }
}

/// A cycle (spin or combo) selector over `count` choices (stock
/// `SpinControl_Key`): right or a primary press while hovered moves to
/// the next with wrap, left to the previous with wrap; `Cycle(new)` with
/// `Moved`. With `count` 0 nothing moves and the input is unhandled; an
/// out-of-range `index` is first reduced modulo `count`.
pub fn step_cycle(index: &mut usize, count: usize, input: UiInput, hovered: bool) -> Reply {
    if count == 0 {
        return Reply::UNHANDLED;
    }
    *index %= count;
    // SpinControl_Key: right and K_MOUSE1 advance with wrap, left
    // retreats with wrap. The press needs hover here (module docs).
    let forward = match input {
        UiInput::Nav(Nav::Right) => Some(true),
        UiInput::Nav(Nav::Left) => Some(false),
        UiInput::Press(PointerButton::Primary) if hovered => Some(true),
        _ => None,
    };
    match forward {
        Some(true) => {
            *index += 1;
            if *index >= count {
                *index = 0;
            }
            Reply::new(Some(WidgetAction::Cycle(*index)), Feedback::Moved)
        }
        Some(false) => {
            *index = if *index == 0 { count - 1 } else { *index - 1 };
            Reply::new(Some(WidgetAction::Cycle(*index)), Feedback::Moved)
        }
        None => Reply::UNHANDLED,
    }
}
