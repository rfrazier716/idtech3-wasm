//! Buttons, toggles, sliders and cycle selectors.
//!
//! Oracles: `oracle_radio_key`, `oracle_slider_key` and
//! `oracle_spin_key` transcribe `RadioButton_Key`, `Slider_Key` and
//! `SpinControl_Key` in `engine/code/q3_ui/ui_qmenu.c` (with stock key
//! numbers, through `decode_stock`), and their returned sounds map to
//! `Feedback` as the `widget` module docs say. Where the crate
//! deliberately differs (presses need hover; an unchanged slider
//! press is Silent), the oracle takes the hover gate as a parameter
//! and the difference is asserted separately.

mod common;

use ui::{
    Feedback, Nav, PointerButton, Rect, Reply, SliderSpec, UiInput, WidgetAction, decode_stock,
    step_button, step_cycle, step_slider, step_toggle,
};

// Stock key numbers (keycodes.h; checked against the header in input.rs).
const K_ENTER: i32 = 13;
const K_KP_ENTER: i32 = 169;
const K_LEFT: i32 = 134;
const K_RIGHT: i32 = 135;
const K_MOUSE1: i32 = 178;
const K_MOUSE2: i32 = 179;
const K_MOUSE3: i32 = 180;
const K_JOY1: i32 = 185;

fn input(key: i32) -> UiInput {
    decode_stock(common::press(key)).expect("decoded")
}

/// RadioButton_Key: K_MOUSE1 only with mouse focus; K_JOY1..4,
/// K_ENTER, K_KP_ENTER, left and right flip. Returns the sound:
/// move (1) or none (0). AUX buttons decode to Accept here but stock
/// RadioButton_Key does not list them; Menu_DefaultKey's activate arm
/// would fire the callback without flipping, so the crate flipping on
/// Accept is the documented generalization, tested as such below.
fn oracle_radio_key(value: &mut bool, key: i32, mouse_focus: bool) -> i32 {
    match key {
        K_MOUSE1 if !mouse_focus => 0,
        K_MOUSE1 | K_JOY1 | K_ENTER | K_KP_ENTER | K_LEFT | K_RIGHT => {
            *value = !*value;
            1
        }
        _ => 0,
    }
}

/// Slider_Key over integer values: left/right step 1 refusing at the
/// ends (buzz), K_MOUSE1 sets from the track fraction. Sounds:
/// move 1, buzz 2, none 0.
fn oracle_slider_key(
    value: &mut i32,
    min: i32,
    max: i32,
    key: i32,
    cursor_x: i32,
    track_x: i32,
) -> i32 {
    // SLIDER_RANGE 10, SMALLCHAR_WIDTH 8 (ui_local.h, q_shared.h).
    match key {
        K_MOUSE1 => {
            let x = cursor_x - track_x;
            let old = *value;
            *value = ((x as f32 / (10.0 * 8.0)) * (max - min) as f32 + min as f32) as i32;
            if *value < min {
                *value = min;
            } else if *value > max {
                *value = max;
            }
            if *value != old { 1 } else { 0 }
        }
        K_LEFT => {
            if *value > min {
                *value -= 1;
                1
            } else {
                2
            }
        }
        K_RIGHT => {
            if *value < max {
                *value += 1;
                1
            } else {
                2
            }
        }
        _ => 0,
    }
}

/// SpinControl_Key: right and K_MOUSE1 advance with wrap, left
/// retreats with wrap.
fn oracle_spin_key(index: &mut i32, numitems: i32, key: i32) -> i32 {
    match key {
        K_RIGHT | K_MOUSE1 => {
            *index += 1;
            if *index >= numitems {
                *index = 0;
            }
            1
        }
        K_LEFT => {
            *index -= 1;
            if *index < 0 {
                *index = numitems - 1;
            }
            1
        }
        _ => 0,
    }
}

fn feedback_of(sound: i32) -> Feedback {
    match sound {
        1 => Feedback::Moved,
        2 => Feedback::Refused,
        _ => Feedback::Unhandled,
    }
}

#[test]
fn button_activates_on_accept_and_hovered_press() {
    let activate = Reply::new(Some(WidgetAction::Activate), Feedback::Moved);
    assert_eq!(step_button(UiInput::Nav(Nav::Accept), false), activate);
    assert_eq!(step_button(UiInput::Nav(Nav::Accept), true), activate);
    assert_eq!(
        step_button(UiInput::Press(PointerButton::Primary), true),
        activate
    );
    assert_eq!(
        step_button(UiInput::Press(PointerButton::Middle), true),
        activate
    );
    assert_eq!(
        step_button(UiInput::Press(PointerButton::Primary), false),
        Reply::UNHANDLED
    );
    assert_eq!(
        step_button(UiInput::Press(PointerButton::Middle), false),
        Reply::UNHANDLED
    );
    assert_eq!(
        step_button(UiInput::Press(PointerButton::Secondary), true),
        Reply::UNHANDLED
    );
    for other in [
        UiInput::Nav(Nav::Up),
        UiInput::Nav(Nav::Cancel),
        UiInput::Char(b'a'),
        UiInput::Key(b'a'),
        UiInput::Wheel(1),
    ] {
        assert_eq!(step_button(other, true), Reply::UNHANDLED, "{other:?}");
    }
}

#[test]
fn toggle_matches_radio_button_key() {
    for key in [
        K_MOUSE1, K_MOUSE2, K_MOUSE3, K_JOY1, K_ENTER, K_KP_ENTER, K_LEFT, K_RIGHT, 132, 27,
    ] {
        for hovered in [false, true] {
            let mut value = false;
            let mut oracle = false;
            let sound = oracle_radio_key(&mut oracle, key, hovered);
            let reply = step_toggle(&mut value, input(key), hovered);
            assert_eq!(value, oracle, "key {key} hovered {hovered}");
            assert_eq!(
                reply.feedback,
                feedback_of(sound),
                "key {key} hovered {hovered}"
            );
            if sound == 1 {
                assert_eq!(reply.action, Some(WidgetAction::Toggle(value)));
            } else {
                assert_eq!(reply.action, None);
            }
        }
    }
    // Accept from an AUX button flips too (documented generalization).
    let mut value = true;
    let reply = step_toggle(&mut value, input(217), false);
    assert!(!value);
    assert_eq!(reply.feedback, Feedback::Moved);
}

#[test]
fn slider_keys_match_slider_key() {
    let spec = SliderSpec {
        min: 0.0,
        max: 10.0,
        step: 1.0,
        track: Rect::new(100.0, 0.0, 80.0, 16.0),
    };
    let mut state = 0x511de_u64;
    let mut value = 5.0f32;
    let mut oracle = 5i32;
    for _ in 0..2000 {
        let key = if common::lcg(&mut state).is_multiple_of(2) {
            K_LEFT
        } else {
            K_RIGHT
        };
        let sound = oracle_slider_key(&mut oracle, 0, 10, key, 0, 100);
        let reply = step_slider(&mut value, &spec, input(key), false, 0.0);
        assert_eq!(value, oracle as f32);
        assert_eq!(reply.feedback, feedback_of(sound));
        if sound == 1 {
            assert_eq!(reply.action, Some(WidgetAction::Value(value)));
        } else {
            assert_eq!(reply.action, None);
        }
    }
    // Both ends refuse, value unchanged.
    for (start, key) in [(0.0, K_LEFT), (10.0, K_RIGHT)] {
        let mut value = start;
        let reply = step_slider(&mut value, &spec, input(key), false, 0.0);
        assert_eq!(value, start);
        assert_eq!(reply, Reply::new(None, Feedback::Refused));
    }
}

#[test]
fn slider_pointer_matches_track_math() {
    // Track x=100 w=80 is the stock SLIDER_RANGE*SMALLCHAR_WIDTH span.
    let spec = SliderSpec {
        min: 0.0,
        max: 10.0,
        step: 1.0,
        track: Rect::new(100.0, 0.0, 80.0, 16.0),
    };
    for cursor_x in [0, 60, 99, 100, 108, 140, 179, 180, 181, 260] {
        let mut oracle = 5i32;
        let sound = oracle_slider_key(&mut oracle, 0, 10, K_MOUSE1, cursor_x, 100);
        let mut value = 5.0f32;
        let reply = step_slider(
            &mut value,
            &spec,
            UiInput::Press(PointerButton::Primary),
            true,
            cursor_x as f32,
        );
        // The crate keeps the unsnapped float; the oracle truncates to
        // the stock int, so compare against the same fraction in f32.
        let fraction = (cursor_x as f32 - 100.0) / 80.0;
        let expect = (fraction * 10.0).clamp(0.0, 10.0);
        assert_eq!(value.to_bits(), expect.to_bits(), "cursor {cursor_x}");
        assert_eq!(value as i32, oracle, "cursor {cursor_x} truncates to stock");
        if expect != 5.0 {
            assert_eq!(reply.feedback, Feedback::Moved);
            assert_eq!(reply.action, Some(WidgetAction::Value(value)));
        } else {
            // Unchanged press: Silent here, no sound in stock.
            assert_eq!(sound, 0);
            assert_eq!(reply, Reply::new(None, Feedback::Silent));
        }
    }
}

#[test]
fn slider_press_needs_hover() {
    let spec = SliderSpec {
        min: 0.0,
        max: 10.0,
        step: 1.0,
        track: Rect::new(100.0, 0.0, 80.0, 16.0),
    };
    let mut value = 5.0;
    let reply = step_slider(
        &mut value,
        &spec,
        UiInput::Press(PointerButton::Primary),
        false,
        180.0,
    );
    assert_eq!(reply, Reply::UNHANDLED);
    assert_eq!(value, 5.0);
    // Accept is unhandled so focus activation can fire.
    let reply = step_slider(&mut value, &spec, UiInput::Nav(Nav::Accept), true, 180.0);
    assert_eq!(reply, Reply::UNHANDLED);
}

#[test]
fn slider_nan_value_clamps_to_min() {
    let spec = SliderSpec {
        min: 2.0,
        max: 10.0,
        step: 1.0,
        track: Rect::new(100.0, 0.0, 80.0, 16.0),
    };
    let mut value = f32::NAN;
    let reply = step_slider(&mut value, &spec, UiInput::Nav(Nav::Right), false, 0.0);
    assert_eq!(value, 3.0);
    assert_eq!(reply.action, Some(WidgetAction::Value(3.0)));
    let mut value = f32::NAN;
    let reply = step_slider(&mut value, &spec, UiInput::Nav(Nav::Left), false, 0.0);
    assert_eq!(value, 2.0, "clamped to min, then refused");
    assert_eq!(reply.feedback, Feedback::Refused);
    // The clamp rewrote the value, so the reply carries it: the game
    // is told, not left with a silently changed value.
    assert_eq!(reply.action, Some(WidgetAction::Value(2.0)));
    let mut value = f32::NAN;
    step_slider(
        &mut value,
        &spec,
        UiInput::Press(PointerButton::Primary),
        true,
        140.0,
    );
    assert!(value.is_finite());
}

#[test]
fn cycle_matches_spin_control_key() {
    let mut state = 0xc7c1e_u64;
    for count in [1usize, 2, 3, 7] {
        let mut index = 0usize;
        let mut oracle = 0i32;
        for _ in 0..1000 {
            let key = [K_LEFT, K_RIGHT, K_MOUSE1][(common::lcg(&mut state) % 3) as usize];
            let sound = oracle_spin_key(&mut oracle, count as i32, key);
            let reply = step_cycle(&mut index, count, input(key), true);
            assert_eq!(index, oracle as usize, "count {count}");
            assert_eq!(reply.feedback, feedback_of(sound));
            assert_eq!(reply.action, Some(WidgetAction::Cycle(index)));
        }
    }
}

#[test]
fn cycle_press_needs_hover() {
    let mut index = 1usize;
    let reply = step_cycle(&mut index, 3, UiInput::Press(PointerButton::Primary), false);
    assert_eq!(reply, Reply::UNHANDLED);
    assert_eq!(index, 1);
    let reply = step_cycle(&mut index, 3, UiInput::Nav(Nav::Accept), true);
    assert_eq!(reply, Reply::UNHANDLED);
    assert_eq!(index, 1);
}

#[test]
fn cycle_zero_count_is_unhandled() {
    let mut index = 5usize;
    for input in [
        UiInput::Nav(Nav::Left),
        UiInput::Nav(Nav::Right),
        UiInput::Press(PointerButton::Primary),
    ] {
        assert_eq!(step_cycle(&mut index, 0, input, true), Reply::UNHANDLED);
        assert_eq!(index, 5, "untouched at count 0");
    }
    // Out-of-range index reduces modulo count first.
    let mut index = 7usize;
    let reply = step_cycle(&mut index, 3, UiInput::Nav(Nav::Right), false);
    assert_eq!(index, 2, "7 % 3 = 1, then next");
    assert_eq!(reply.action, Some(WidgetAction::Cycle(2)));
}

#[test]
fn reply_handled_tracks_feedback() {
    for feedback in [
        Feedback::Unhandled,
        Feedback::Silent,
        Feedback::Moved,
        Feedback::Refused,
        Feedback::Out,
    ] {
        let reply = Reply::new(None, feedback);
        assert_eq!(reply.handled(), feedback != Feedback::Unhandled);
    }
    assert!(!Reply::UNHANDLED.handled());
    assert_eq!(Reply::default(), Reply::UNHANDLED);
}
