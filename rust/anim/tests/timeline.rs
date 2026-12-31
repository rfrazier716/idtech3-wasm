//! Layer 1 frame runner: each kept stock behavior from the
//! `anim::timeline` docs, plus a reference model of the stock runner
//! written in this test (from the behavior, not copied) swept against
//! the crate.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`.

#[test]
#[ignore = "fill: from_fps: fps 0 counts as 1, both lerps 1000/fps, negative count is reversed with abs count"]
fn from_fps_stock_conversion() {}

#[test]
#[ignore = "fill: first step from Default starts the clip; anim_start = frame_time + initial_lerp"]
fn first_step_starts_clip_after_initial_lerp() {}

#[test]
#[ignore = "fill: same clip, flipped toggle restarts it; same clip same toggle does not"]
fn toggle_restarts_same_clip() {}

#[test]
#[ignore = "fill: frames advance once per frame_lerp_ms, old_frame trails frame"]
fn frames_advance_at_frame_lerp() {}

#[test]
#[ignore = "fill: speed_scale multiplies the frame index (truncated), not the lerp duration; 1.5 haste case"]
fn speed_scale_scales_frame_index() {}

#[test]
#[ignore = "fill: looping clip wraps into its last loop_frames frames"]
fn looping_wraps_into_loop_frames() {}

#[test]
#[ignore = "fill: non-looping clip holds its last frame and frame_time follows now"]
fn non_looping_holds_last_frame() {}

#[test]
#[ignore = "fill: flipflop plays forward then backward over 2 * num_frames"]
fn flipflop_forward_then_back() {}

#[test]
#[ignore = "fill: reversed plays last to first"]
fn reversed_plays_last_to_first() {}

#[test]
#[ignore = "fill: frame_time more than 200 ms ahead is pulled to now; old_frame_time ahead is pulled to now"]
fn frame_times_clamped_to_now() {}

#[test]
#[ignore = "fill: back_lerp is 1 - (now - old)/(frame - old), 0 when equal, in [0, 1] over a sweep"]
fn back_lerp_stock_formula() {}

#[test]
#[ignore = "fill: frame_lerp_ms 0 never advances and does not divide by zero"]
fn zero_frame_lerp_holds() {}

#[test]
#[ignore = "fill: unknown clip id is Err(UnknownClip) and leaves the LerpFrame unchanged (bitwise)"]
fn unknown_clip_is_error_and_state_unchanged() {}

#[test]
#[ignore = "fill: reset snaps both frames to the first displayed frame (last for reversed), back_lerp 0"]
fn reset_snaps_to_first_frame() {}

#[test]
#[ignore = "fill: apply_to writes frame, old_frame, back_lerp and no other SceneEntity field"]
fn apply_to_writes_only_frame_fields() {}

#[test]
#[ignore = "fill: test-local reference model of the stock runner agrees bitwise over clip kinds, speeds and irregular frame times"]
fn agrees_with_reference_model_over_sweep() {}
