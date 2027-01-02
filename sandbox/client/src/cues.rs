//! Movement cues: which sound a pair of snapshots asks for.
//!
//! The server publishes where the player is, how fast, and what
//! they stand on. It publishes no event for a jump or a landing, so
//! the client works them out from what changed between one
//! snapshot and the next. A teleport is different: the server marks
//! it in the player's flags. Pure logic over a few numbers a frame,
//! so it is tested natively without a host.

use sandbox_shared as shared;

// ANCHOR: cue
/// A sound the player's own movement asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Jump,
    Land,
    Teleport,
}
// ANCHOR_END: cue

/// Upward speed, in units per second, above which leaving the floor
/// counts as a jump. The jump itself leaves at 270; stepping off a
/// ledge leaves at zero or below, and the floor's own slopes stay
/// well under this.
pub const JUMP_SPEED: f32 = 100.0;

/// Downward speed, in units per second, below which meeting the
/// floor makes no sound. Stock `PM_CrashLand` squares the speed and
/// scales it by 0.0001, then returns when the result is under 1:
/// that is a speed of 100.
pub const LAND_SPEED: f32 = 100.0;

// ANCHOR: feet
/// What the last snapshot said about the player's feet.
#[derive(Clone, Copy, Debug, Default)]
pub struct Feet {
    /// Whether the last snapshot had the player on the floor;
    /// `None` before the first.
    grounded: Option<bool>,
    /// The vertical speed of the latest snapshot with the player in
    /// the air. The snapshot that shows the landing has the speed
    /// already clipped to zero by the floor, so the impact speed is
    /// the one before it.
    fall: f32,
}

impl Feet {
    /// Compare this frame's snapshot with the last. The same
    /// snapshot seen on two frames changes nothing, so this may be
    /// called every frame.
    pub fn step(&mut self, grounded: bool, vertical_speed: f32) -> Option<Cue> {
        let before = self.grounded.replace(grounded);
        if !grounded {
            self.fall = vertical_speed;
        }
        match (before, grounded) {
            (Some(true), false) if vertical_speed > JUMP_SPEED => Some(Cue::Jump),
            (Some(false), true) if self.fall < -LAND_SPEED => Some(Cue::Land),
            _ => None,
        }
    }
}
// ANCHOR_END: feet

// ANCHOR: teleports
/// Whether the server has moved the player between two snapshots.
///
/// The server flips one bit of the player's flags each time it
/// teleports them and leaves it alone otherwise, so a difference
/// between this snapshot and the last is a teleport. Comparing the
/// bit, not counting events, means a snapshot the network dropped
/// cannot lose the cue: the next one still differs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Teleports {
    bit: Option<bool>,
}

impl Teleports {
    pub fn step(&mut self, eflags: i32) -> Option<Cue> {
        let bit = eflags & shared::EF_TELEPORT_BIT != 0;
        let before = self.bit.replace(bit);
        (before.is_some_and(|b| b != bit)).then_some(Cue::Teleport)
    }
}
// ANCHOR_END: teleports

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jump_then_a_landing() {
        let mut feet = Feet::default();
        assert_eq!(feet.step(true, 0.0), None);
        assert_eq!(feet.step(false, 270.0), Some(Cue::Jump));
        assert_eq!(feet.step(false, 100.0), None);
        assert_eq!(feet.step(false, -230.0), None);
        assert_eq!(feet.step(true, 0.0), Some(Cue::Land));
        assert_eq!(feet.step(true, 0.0), None);
    }

    #[test]
    fn the_same_snapshot_twice_is_one_cue() {
        let mut feet = Feet::default();
        feet.step(true, 0.0);
        assert_eq!(feet.step(false, 270.0), Some(Cue::Jump));
        assert_eq!(feet.step(false, 270.0), None);
    }

    #[test]
    fn walking_off_a_ledge_is_not_a_jump() {
        let mut feet = Feet::default();
        feet.step(true, 0.0);
        assert_eq!(feet.step(false, -20.0), None);
    }

    #[test]
    fn a_short_step_down_is_not_a_landing() {
        let mut feet = Feet::default();
        feet.step(true, 0.0);
        feet.step(false, -40.0);
        assert_eq!(feet.step(true, 0.0), None);
    }

    #[test]
    fn a_session_that_begins_in_the_air_lands_once() {
        let mut feet = Feet::default();
        assert_eq!(feet.step(false, -60.0), None);
        assert_eq!(feet.step(false, -300.0), None);
        assert_eq!(feet.step(true, 0.0), Some(Cue::Land));
    }

    #[test]
    fn a_flipped_bit_is_a_teleport_and_a_steady_one_is_not() {
        let mut tele = Teleports::default();
        assert_eq!(
            tele.step(0),
            None,
            "the first snapshot only sets the baseline"
        );
        assert_eq!(tele.step(0), None);
        assert_eq!(tele.step(shared::EF_TELEPORT_BIT), Some(Cue::Teleport));
        assert_eq!(tele.step(shared::EF_TELEPORT_BIT), None);
        assert_eq!(tele.step(0), Some(Cue::Teleport), "the bit alternates");
    }

    #[test]
    fn a_session_that_starts_with_the_bit_set_does_not_chime() {
        let mut tele = Teleports::default();
        assert_eq!(tele.step(shared::EF_TELEPORT_BIT), None);
    }
}
