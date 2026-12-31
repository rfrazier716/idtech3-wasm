//! Layer 1: frame-indexed clip timelines, the stock client's frame
//! runner.
//!
//! A game describes each clip of a frame-indexed model (an MD3
//! character's legs or torso, a first-person weapon, a buildable, an
//! animated map object, a shell preview) as a [`ClipDesc`] in a table
//! it owns, keeps one [`LerpFrame`] per animated part inside its own
//! entity record, steps it once per render frame with
//! [`step_lerp_frame`], and writes the result into the part's
//! `contracts::SceneEntity` with [`LerpFrame::apply_to`]. Nothing here
//! knows which clip means running or reloading; the game picks the
//! clip id and the toggle every frame.
//!
//! Behavior kept from the stock frame runner (each is observable as
//! which frames a player sees, and each has a case in
//! `tests/timeline.rs`):
//!
//! - a new clip, or the same clip with the toggle flipped, starts
//!   `initial_lerp_ms` after the current frame time, blending from
//!   whatever frame was showing;
//! - frames advance every `frame_lerp_ms`; the frame index is the
//!   integer frame count since the clip start, multiplied by
//!   `speed_scale` and truncated (so a scale changes the index, not
//!   the lerp duration);
//! - past the end, a looping clip wraps into its last `loop_frames`
//!   frames and a non-looping clip holds its last frame;
//! - flip-flop clips play forward then backward over twice the frames;
//!   reversed clips play last to first;
//! - a frame time more than 200 ms ahead of now is pulled back to now,
//!   and an old frame time ahead of now is pulled back to now;
//! - `back_lerp` is `1 - (now - old) / (frame - old)`, `0` when the two
//!   times are equal;
//! - a clip with `frame_lerp_ms == 0` never advances.
//!
//! Integer time throughout (milliseconds, `i32`, as stock); the only
//! floats are `speed_scale` and `back_lerp`, with the stock arithmetic
//! order pinned in each body's fill note.

use contracts::SceneEntity;

use crate::{AnimError, ClipId};

/// One clip of a frame-indexed model: a run of model frames and how to
/// play it. Plain data the game builds (from its own config format;
/// see [`ClipDesc::from_fps`] for the stock conversions) and owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipDesc {
    /// The model frame the clip starts at.
    pub first_frame: i32,
    /// Frames in the clip (positive; a reversed clip is `reversed`,
    /// not a negative count).
    pub num_frames: i32,
    /// How many trailing frames a looping clip repeats; 0 holds the
    /// last frame instead of looping.
    pub loop_frames: i32,
    /// Milliseconds per frame; 0 never advances.
    pub frame_lerp_ms: i32,
    /// Milliseconds to blend into the clip's first frame when it starts.
    pub initial_lerp_ms: i32,
    /// Plays last frame to first.
    pub reversed: bool,
    /// Plays forward, then backward, over `2 * num_frames`.
    pub flipflop: bool,
}

impl ClipDesc {
    /// The stock conversion from a config row (first frame, frame
    /// count, loop frames, frames per second): `fps == 0` counts as 1,
    /// `frame_lerp_ms` and `initial_lerp_ms` are both `1000 / fps`
    /// (integer division), and a negative `num_frames` means reversed
    /// with its absolute value as the count. `flipflop` is false; a
    /// game sets it on the clips its own rules make flip-flop.
    /// Parsing the config text is the game's (formats differ per game).
    pub fn from_fps(first_frame: i32, num_frames: i32, loop_frames: i32, fps: i32) -> Self {
        let _ = (first_frame, num_frames, loop_frames, fps);
        todo!("fill: fps 0 -> 1; both lerps 1000 / fps; negative count -> reversed, abs")
    }
}

/// Playback state of one animated part. The game keeps one per part
/// in its entity record; [`Default`] is "no clip yet", and the first
/// [`step_lerp_frame`] starts whatever clip it is given.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LerpFrame {
    /// The clip playing, `None` before the first step.
    pub clip: Option<ClipId>,
    /// The toggle the clip was started with; flipping it restarts the
    /// same clip (the stock toggle bit).
    pub toggle: bool,
    pub old_frame: i32,
    pub frame: i32,
    pub old_frame_time_ms: i32,
    pub frame_time_ms: i32,
    /// When the clip's first frame is reached (start plus initial lerp).
    pub anim_start_ms: i32,
    /// How far `frame` is from being reached: 1 shows `old_frame`, 0
    /// shows `frame`. The renderer's `back_lerp`.
    pub back_lerp: f32,
}

impl LerpFrame {
    /// Snaps to `clip`'s first displayed frame at `time_ms` with no
    /// blend: both frames that frame, both times `time_ms`, `back_lerp`
    /// 0 (the stock clear, used on spawn and teleport). `Err` leaves
    /// `self` unchanged.
    pub fn reset(
        &mut self,
        clips: &[ClipDesc],
        clip: ClipId,
        toggle: bool,
        time_ms: i32,
    ) -> Result<(), AnimError> {
        let _ = (clips, clip, toggle, time_ms);
        todo!(
            "fill: bounds check; start the clip at time_ms; frame = old_frame = displayed first frame; back_lerp 0"
        )
    }

    /// Writes `frame`, `old_frame` and `back_lerp` into `entity`,
    /// nothing else.
    pub fn apply_to(&self, entity: &mut SceneEntity) {
        let _ = entity;
        todo!("fill: copy the three fields")
    }
}

/// Advances `lf` to `time_ms` playing `clip` (with `toggle`) from
/// `clips`, at `speed_scale` (1.0 normal; the stock haste scale is
/// 1.5). Restarts when the clip or toggle differs from `lf`'s, then
/// runs the stock frame stepping listed in the module docs.
///
/// `Err(UnknownClip)` when `clip` is not in `clips`; `lf` is then
/// unchanged (stock raises a fatal error there).
pub fn step_lerp_frame(
    lf: &mut LerpFrame,
    clips: &[ClipDesc],
    clip: ClipId,
    toggle: bool,
    time_ms: i32,
    speed_scale: f32,
) -> Result<(), AnimError> {
    let _ = (lf, clips, clip, toggle, time_ms, speed_scale);
    todo!(
        "fill: bounds check first; restart on clip/toggle change (anim_start = frame_time + initial_lerp); \
         when time >= frame_time: old <- current, next frame time (initial lerp or + frame_lerp), \
         f = (frame_time - anim_start) / frame_lerp, f = (f as f32 * speed_scale) as i32, \
         flipflop doubles num_frames, wrap into loop_frames or hold last (frame_time = time), \
         reversed / flipflop index, frame_time = max(frame_time, time); \
         then clamp frame_time to time + 200 and old_frame_time to time; back_lerp stock formula"
    )
}
