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
    let f = axes.forward as f32;
    let r = axes.right as f32;
    let u = axes.up as f32;
    let max_axis = f.abs().max(r.abs()).max(u.abs());
    let len = crate::math::sqrt(f * f + r * r + u * u);
    if len == 0.0 {
        return 0.0;
    }
    speed * max_axis / (127.0 * len)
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
    let mut view = [0.0; 3];
    for i in 0..3 {
        // The stock 16-bit angle circle: the sum wraps to a signed
        // short before it means degrees.
        let mut temp = (cmd_angles[i].wrapping_add(delta_angles[i])) as i16;
        if i == 0 {
            if temp > pitch_limit {
                delta_angles[0] = pitch_limit as i32 - cmd_angles[0];
                temp = pitch_limit;
            } else if temp < -pitch_limit {
                delta_angles[0] = -pitch_limit as i32 - cmd_angles[0];
                temp = -pitch_limit;
            }
        }
        view[i] = temp as f32 * (360.0 / 65536.0);
    }
    view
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
    start: i32,
    now: i32,
    end: i32,
    max_slice_ms: i32,
}

impl CommandSlices {
    /// Where slicing starts after the catch-up bound: the game's new
    /// command time if it ran no slice at all.
    pub fn start_time(&self) -> i32 {
        self.start
    }
}

impl Iterator for CommandSlices {
    type Item = CommandSlice;

    fn next(&mut self) -> Option<CommandSlice> {
        if self.now >= self.end {
            return None;
        }
        let remaining = self.end - self.now;
        let msec = if remaining < self.max_slice_ms {
            remaining
        } else {
            self.max_slice_ms
        };
        self.now += msec;
        Some(CommandSlice {
            end_time: self.now,
            msec,
        })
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
    let max_slice_ms = if limits.max_slice_ms < 1 {
        1
    } else {
        limits.max_slice_ms
    };
    if final_time <= command_time {
        // Time does not run backward: no slices, and the start is
        // where the game already is.
        return CommandSlices {
            start: command_time,
            now: command_time,
            end: command_time,
            max_slice_ms,
        };
    }
    let mut start = command_time;
    if let Some(max_catch_up) = limits.max_catch_up_ms {
        let max_catch_up = if max_catch_up < 0 { 0 } else { max_catch_up };
        // i64 span so extreme command times cannot overflow.
        if final_time as i64 - command_time as i64 > max_catch_up as i64 {
            start = final_time - max_catch_up;
        }
    }
    CommandSlices {
        start,
        now: start,
        end: final_time,
        max_slice_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(slices: CommandSlices) -> ([CommandSlice; 32], usize) {
        let mut out = [CommandSlice {
            end_time: 0,
            msec: 0,
        }; 32];
        let mut count = 0;
        for slice in slices {
            out[count] = slice;
            count += 1;
        }
        (out, count)
    }

    #[test]
    fn cmd_scale_normalizes_axes() {
        let axes = |forward, right, up| MoveAxes { forward, right, up };
        let scale = cmd_scale(axes(127, 0, 0), 320.0);
        assert!((scale - 320.0 / 127.0).abs() < 1e-5);
        // Two full axes: wish vector length is still 320, not 452.5.
        let scale = cmd_scale(axes(127, 127, 0), 320.0);
        let wish_len = crate::math::length([127.0 * scale, 127.0 * scale, 0.0]);
        assert!((wish_len - 320.0).abs() < 1e-3, "{wish_len}");
        assert_eq!(cmd_scale(axes(0, 0, 0), 320.0), 0.0);
        let scale = cmd_scale(axes(-64, 0, 0), 320.0);
        assert!((64.0 * scale - 320.0 * 64.0 / 127.0).abs() < 1e-3);
    }

    #[test]
    fn pitch_clamps_and_rewrites_delta() {
        let mut delta = [0; 3];
        let view = update_view_angles([20000, 0, 0], &mut delta, 16000);
        assert!((view[0] - 16000.0 * 360.0 / 65536.0).abs() < 1e-4);
        assert_eq!(delta[0], -4000);
        // The next identical command stays clamped, delta stable.
        let view = update_view_angles([20000, 0, 0], &mut delta, 16000);
        assert!((view[0] - 16000.0 * 360.0 / 65536.0).abs() < 1e-4);
        assert_eq!(delta[0], -4000);
        let mut delta = [0; 3];
        let view = update_view_angles([-20000, 0, 0], &mut delta, 16000);
        assert!((view[0] - -16000.0 * 360.0 / 65536.0).abs() < 1e-4);
        assert_eq!(delta[0], 4000);
    }

    #[test]
    fn yaw_wraps_on_the_short_circle() {
        let mut delta = [0, 10000, 0];
        let view = update_view_angles([0, 30000, 0], &mut delta, 16000);
        assert!((view[1] - -140.27344).abs() < 1e-3, "yaw {}", view[1]);
        assert_eq!(delta[1], 10000, "yaw delta unchanged");
    }

    #[test]
    fn slices_sum_to_total_and_respect_cap() {
        let (slices, count) = collect(slice_command_time(1000, 1150, SliceLimits::STOCK));
        assert_eq!(count, 3);
        assert_eq!(
            &slices[..3],
            &[
                CommandSlice {
                    end_time: 1066,
                    msec: 66
                },
                CommandSlice {
                    end_time: 1132,
                    msec: 66
                },
                CommandSlice {
                    end_time: 1150,
                    msec: 18
                },
            ]
        );
        assert_eq!(slices[..count].iter().map(|s| s.msec).sum::<i32>(), 150);
        let fixed = SliceLimits {
            max_slice_ms: 8,
            max_catch_up_ms: Some(1000),
        };
        let (slices, count) = collect(slice_command_time(1000, 1150, fixed));
        assert_eq!(count, 19);
        assert!(slices[..18].iter().all(|s| s.msec == 8));
        assert_eq!(slices[18].msec, 6);
        assert_eq!(slices[..count].iter().map(|s| s.msec).sum::<i32>(), 150);
        assert_eq!(slices[count - 1].end_time, 1150);
    }

    #[test]
    fn slicing_bounds_catch_up_and_refuses_backward_time() {
        let slices = slice_command_time(0, 5000, SliceLimits::STOCK);
        assert_eq!(slices.start_time(), 4000);
        assert_eq!(slices.map(|s| s.msec).sum::<i32>(), 1000);
        assert_eq!(slice_command_time(1000, 900, SliceLimits::STOCK).count(), 0);
        assert_eq!(
            slice_command_time(1000, 1000, SliceLimits::STOCK).count(),
            0
        );
        let zero_cap = SliceLimits {
            max_slice_ms: 0,
            max_catch_up_ms: None,
        };
        let (slices, count) = collect(slice_command_time(0, 3, zero_cap));
        assert_eq!(count, 3);
        assert!(slices[..count].iter().all(|s| s.msec == 1));
    }
}
