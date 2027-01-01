//! Buttons, toggles, sliders and cycle selectors.
//!
//! Oracles: `oracle_radio_key`, `oracle_slider_key` and
//! `oracle_spin_key` transcribe `RadioButton_Key`, `Slider_Key` and
//! `SpinControl_Key` in `engine/code/q3_ui/ui_qmenu.c` (with stock key
//! numbers, through `decode_stock`), and their returned sounds map to
//! `Feedback` as the `widget` module docs say.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

#[test]
#[ignore = "fill: Accept and hovered Press(Primary) or Press(Middle): Activate + Moved; Press(Secondary), unhovered press and other input: UNHANDLED"]
fn button_activates_on_accept_and_hovered_press() {}

#[test]
#[ignore = "fill: every decoded input, hovered and not: value and feedback equal oracle_radio_key (with the hover gate stock also has on K_MOUSE1)"]
fn toggle_matches_radio_button_key() {}

#[test]
#[ignore = "fill: step 1 over integer ranges: left/right values and Moved/Refused equal oracle_slider_key, including at both ends"]
fn slider_keys_match_slider_key() {}

#[test]
#[ignore = "fill: hovered press across the track: value equals the oracle's SLIDER_RANGE arithmetic generalized to track.x/track.w, clamped, unsnapped; Silent when unchanged"]
fn slider_pointer_matches_track_math() {}

#[test]
#[ignore = "fill: unhovered press: UNHANDLED, value unchanged (stock unhovered jump not kept)"]
fn slider_press_needs_hover() {}

#[test]
#[ignore = "fill: value NaN: clamped to min before stepping, never NaN out"]
fn slider_nan_value_clamps_to_min() {}

#[test]
#[ignore = "fill: seeded counts and inputs: index and feedback equal oracle_spin_key with wrap both ways"]
fn cycle_matches_spin_control_key() {}

#[test]
#[ignore = "fill: unhovered press: UNHANDLED (stock cycles wherever the click lands; not kept)"]
fn cycle_press_needs_hover() {}

#[test]
#[ignore = "fill: count 0: UNHANDLED, index untouched; out-of-range index reduced modulo count first"]
fn cycle_zero_count_is_unhandled() {}

#[test]
#[ignore = "fill: Reply::handled is false exactly for Feedback::Unhandled"]
fn reply_handled_tracks_feedback() {}
