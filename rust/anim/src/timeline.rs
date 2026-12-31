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
//! - a clip with `frame_lerp_ms == 0` never advances (an addition:
//!   stock divides by it; stock config conversion never produces it);
//! - the first step on a [`LerpFrame::default`] starts from the
//!   current time (an addition so `Default` is usable; stock state
//!   always carries a frame time).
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
        let fps = if fps == 0 { 1 } else { fps };
        let lerp = 1000 / fps;
        ClipDesc {
            first_frame,
            num_frames: num_frames.wrapping_abs(),
            loop_frames,
            frame_lerp_ms: lerp,
            initial_lerp_ms: lerp,
            reversed: num_frames < 0,
            flipflop: false,
        }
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
    /// The stock clear, used on spawn and teleport: both frames
    /// `first_frame` (even for a reversed clip, as stock), both times
    /// `time_ms`, `back_lerp` 0, and the clip starting
    /// `initial_lerp_ms` after `time_ms`, so the first frame blends in
    /// over that period exactly as a clip switch does. `Err` leaves
    /// `self` unchanged.
    pub fn reset(
        &mut self,
        clips: &[ClipDesc],
        clip: ClipId,
        toggle: bool,
        time_ms: i32,
    ) -> Result<(), AnimError> {
        let desc = clips
            .get(clip.0 as usize)
            .ok_or(AnimError::UnknownClip(clip))?;
        self.clip = Some(clip);
        self.toggle = toggle;
        self.old_frame = desc.first_frame;
        self.frame = desc.first_frame;
        self.old_frame_time_ms = time_ms;
        self.frame_time_ms = time_ms;
        self.anim_start_ms = time_ms.wrapping_add(desc.initial_lerp_ms);
        self.back_lerp = 0.0;
        Ok(())
    }

    /// Writes `frame`, `old_frame` and `back_lerp` into `entity`,
    /// nothing else.
    pub fn apply_to(&self, entity: &mut SceneEntity) {
        entity.frame = self.frame;
        entity.old_frame = self.old_frame;
        entity.back_lerp = self.back_lerp;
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
    let desc = *clips
        .get(clip.0 as usize)
        .ok_or(AnimError::UnknownClip(clip))?;
    if lf.clip != Some(clip) || lf.toggle != toggle {
        // Stock CG_SetLerpFrameAnimation sets only the clip, the
        // toggle and the start time; the showing frame keeps blending
        // from where it was. The frame_time seed is the Default
        // addition documented in the module docs.
        if lf.clip.is_none() {
            lf.frame_time_ms = time_ms;
        }
        lf.clip = Some(clip);
        lf.toggle = toggle;
        lf.anim_start_ms = lf.frame_time_ms.wrapping_add(desc.initial_lerp_ms);
        if desc.frame_lerp_ms == 0 {
            // A zero frame lerp never advances (stock divides by it);
            // show the first displayed frame from the restart on.
            lf.frame = if desc.reversed {
                desc.first_frame
                    .wrapping_add(desc.num_frames.max(1))
                    .wrapping_sub(1)
            } else {
                desc.first_frame
            };
        }
    }
    if desc.frame_lerp_ms != 0 && time_ms >= lf.frame_time_ms {
        lf.old_frame = lf.frame;
        lf.old_frame_time_ms = lf.frame_time_ms;
        if time_ms < lf.anim_start_ms {
            lf.frame_time_ms = lf.anim_start_ms;
        } else {
            lf.frame_time_ms = lf.old_frame_time_ms.wrapping_add(desc.frame_lerp_ms);
        }
        let mut f = lf
            .frame_time_ms
            .wrapping_sub(lf.anim_start_ms)
            .wrapping_div(desc.frame_lerp_ms);
        f = (f as f32 * speed_scale) as i32;
        let num = desc.num_frames.max(1);
        let total = if desc.flipflop {
            num.wrapping_mul(2)
        } else {
            num
        };
        if f >= total {
            f = f.wrapping_sub(total);
            if desc.loop_frames > 0 {
                f %= desc.loop_frames;
                f = f.wrapping_add(num.wrapping_sub(desc.loop_frames));
            } else {
                // Stock holds at the doubled count for flip-flop,
                // which maps back to first_frame.
                f = total.wrapping_sub(1);
                lf.frame_time_ms = time_ms;
            }
        }
        if desc.reversed {
            lf.frame = desc
                .first_frame
                .wrapping_add(num.wrapping_sub(1).wrapping_sub(f));
        } else if desc.flipflop && f >= num {
            lf.frame = desc
                .first_frame
                .wrapping_add(num.wrapping_sub(1).wrapping_sub(f % num));
        } else {
            lf.frame = desc.first_frame.wrapping_add(f);
        }
        if lf.frame_time_ms < time_ms {
            lf.frame_time_ms = time_ms;
        }
    }
    if lf.frame_time_ms > time_ms.wrapping_add(200) {
        lf.frame_time_ms = time_ms;
    }
    if lf.old_frame_time_ms > time_ms {
        lf.old_frame_time_ms = time_ms;
    }
    lf.back_lerp = if lf.frame_time_ms == lf.old_frame_time_ms {
        0.0
    } else {
        1.0 - (time_ms.wrapping_sub(lf.old_frame_time_ms) as f32
            / lf.frame_time_ms.wrapping_sub(lf.old_frame_time_ms) as f32)
    };
    Ok(())
}
