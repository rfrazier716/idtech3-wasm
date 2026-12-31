//! Command-side helpers: move axis scaling, view angles from a command,
//! and slicing a command's time span into fixed steps.

use contracts::UserCmd;

use crate::Vec3;

/// The three move axes of a command, -127 to 127 each (stock
/// `forwardmove`, `rightmove`, `upmove`). A copy, so the game can zero
/// an axis its policy ignores (stock walking zeroes `up`) before
/// scaling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoveAxes {
    pub forward: i8,
    pub right: i8,
    pub up: i8,
}

impl MoveAxes {
    pub fn from_usercmd(cmd: &UserCmd) -> Self {
        Self {
            forward: cmd.forward,
            right: cmd.right,
            up: cmd.up,
        }
    }
}

/// The factor that turns move axes into a wish velocity of at most
/// `speed`: `speed * max(|axis|) / (127 * length(axes))`, 0 for no
/// input. Pressing two axes fully gives the same speed as one, not
/// `sqrt(2)` times it.
pub fn cmd_scale(axes: MoveAxes, speed: f32) -> f32 {
    let _ = (axes, speed);
    todo!("fill: axial normalization")
}

/// View angles in degrees for a command's angle shorts plus the
/// game-owned `delta_angles`, as the stock 16-bit angle circle: each
/// sum wraps to a signed short, so yaw and roll wrap at ±180 degrees.
/// Pitch is clamped to ±`pitch_limit` shorts (stock 16000, about 87.9
/// degrees), and when it clamps, `delta_angles[0]` is rewritten so the
/// clamped pitch is where the next command starts from. Whether a dead
/// or frozen player turns at all is the game's: it simply does not
/// call this.
pub fn update_view_angles(
    cmd_angles: [i32; 3],
    delta_angles: &mut [i32; 3],
    pitch_limit: i16,
) -> Vec3 {
    let _ = (cmd_angles, delta_angles, pitch_limit);
    todo!("fill: short wrap, pitch clamp rewriting delta")
}

/// Bounds for [`slice_command_time`]; game-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceLimits {
    /// Longest slice in milliseconds: the fixed step under fixed-rate
    /// movement (stock `pmove_msec`), or the variable-rate cap (stock
    /// 66). Values below 1 are treated as 1.
    pub max_slice_ms: i32,
    /// A span longer than this starts this many milliseconds before the
    /// command's time instead (stock 1000), so a stalled client cannot
    /// queue an unbounded catch-up. `None` for no bound.
    pub max_catch_up_ms: Option<i32>,
}

impl SliceLimits {
    /// Stock variable-rate limits.
    pub const STOCK: Self = Self {
        max_slice_ms: 66,
        max_catch_up_ms: Some(1000),
    };
}

/// One movement step: run it for `msec` milliseconds, ending at
/// `end_time` (what stock writes into the sliced command's time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSlice {
    pub end_time: i32,
    pub msec: i32,
}

/// Slices from [`slice_command_time`], in time order. No allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSlices {
    now: i32,
    end: i32,
    max_slice_ms: i32,
}

impl CommandSlices {
    /// Where slicing starts after the catch-up bound: the game's new
    /// command time if it ran no slice at all.
    pub fn start_time(&self) -> i32 {
        todo!("fill: start after catch-up clamp")
    }
}

impl Iterator for CommandSlices {
    type Item = CommandSlice;

    fn next(&mut self) -> Option<CommandSlice> {
        todo!("fill: min(remaining, max_slice_ms) per step")
    }
}

/// Splits the span from the game's `command_time` to the command's
/// `final_time` into slices of at most `limits.max_slice_ms`, every
/// slice full length but the last. Their `msec` sums to the span
/// (after the catch-up bound) and the last ends at `final_time`. A
/// `final_time` before `command_time` gives no slices: time does not
/// run backward.
pub fn slice_command_time(
    command_time: i32,
    final_time: i32,
    limits: SliceLimits,
) -> CommandSlices {
    let _ = (command_time, final_time, limits);
    todo!("fill: catch-up clamp, cap below 1 is 1")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: cmd_scale"]
    fn cmd_scale_normalizes_axes() {
        // (127, 0, 0) at speed 320 scales to 320 / 127, so wish speed is
        // 320; (127, 127, 0) scales to 320 * 127 / (127 * 127 * sqrt 2),
        // so its wish vector length is 320 too, not 452.5; (0, 0, 0) is
        // 0; (-64, 0, 0) gives wish speed 320 * 64 / 127.
        todo!()
    }

    #[test]
    #[ignore = "fill: update_view_angles"]
    fn pitch_clamps_and_rewrites_delta() {
        // cmd pitch 20000 with delta 0 and limit 16000: view pitch is
        // short2angle(16000), delta[0] becomes -4000; the next command
        // at 20000 again stays at 16000. -20000 clamps to -16000
        // symmetrically.
        todo!()
    }

    #[test]
    #[ignore = "fill: update_view_angles"]
    fn yaw_wraps_on_the_short_circle() {
        // cmd yaw 30000 plus delta 10000 is 40000, which wraps to the
        // short -25536, so yaw is -140.27 degrees; yaw is never clamped
        // and delta[1] is unchanged.
        todo!()
    }

    #[test]
    #[ignore = "fill: slice_command_time"]
    fn slices_sum_to_total_and_respect_cap() {
        // command_time 1000, final_time 1150, cap 66: slices are
        // (1066, 66), (1132, 66), (1150, 18), summing to 150. Fixed 8:
        // every slice is 8 except a final 6 (150 = 18 * 8 + 6).
        todo!()
    }

    #[test]
    #[ignore = "fill: slice_command_time"]
    fn slicing_bounds_catch_up_and_refuses_backward_time() {
        // command_time 0, final_time 5000, STOCK: start_time is 4000 and
        // the slices sum to 1000. final_time before command_time yields
        // nothing. max_slice_ms 0 is treated as 1 (no endless loop).
        todo!()
    }
}
