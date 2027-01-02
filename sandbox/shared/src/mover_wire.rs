//! How a mover's position travels from the server to the client.
//!
//! The server keeps a mover's motion as a `sync` trajectory and
//! writes its pieces into the entity's wire words; the client reads
//! the same words back into the same trajectory and evaluates it at
//! its own render time. Both halves call the one evaluation
//! (`Trajectory::position_at`), so the server's idea of where a door
//! is at time `t` and the picture of it at time `t` cannot drift
//! apart. This is the part both halves must agree on, so it lives in
//! the shared side. Only the two kinds a door or platform uses are
//! carried; anything else reads back as stationary at its base.

use contracts::{Vec3, Word};
use sync::{Trajectory, TrajectoryKind};

use crate::{TR_LINEAR_STOP, TR_STATIONARY, entity_word as ew};

// ANCHOR: wire_kind
/// The stock `trType_t` number for a trajectory kind. Stationary and
/// linear-stop are all a binary mover ever is; the others are not
/// sent by this game.
pub fn tr_type(kind: TrajectoryKind) -> i32 {
    match kind {
        TrajectoryKind::LinearStop => TR_LINEAR_STOP,
        _ => TR_STATIONARY,
    }
}
// ANCHOR_END: wire_kind

/// Write a trajectory into the position channel of an entity's words
/// with `set`, which takes a word index and a value.
pub fn write_pos(trajectory: &Trajectory, mut set: impl FnMut(usize, Word)) {
    set(ew::POS_TR_TYPE, Word::from_i32(tr_type(trajectory.kind)));
    set(ew::POS_TR_TIME, Word::from_i32(trajectory.time_ms));
    set(ew::POS_TR_DURATION, Word::from_i32(trajectory.duration_ms));
    for axis in 0..3 {
        set(
            ew::POS_TR_BASE + axis,
            Word::from_f32(trajectory.base[axis]),
        );
        set(
            ew::POS_TR_DELTA + axis,
            Word::from_f32(trajectory.delta[axis]),
        );
    }
}

fn vec3(words: &[Word], at: usize) -> Vec3 {
    let f = |i: usize| words.get(at + i).map_or(0.0, |w| w.as_f32());
    [f(0), f(1), f(2)]
}

// ANCHOR: read_pos
/// The position trajectory an entity's words describe.
pub fn read_pos(words: &[Word]) -> Trajectory {
    let int = |i: usize| words.get(i).map_or(0, |w| w.as_i32());
    let kind = if int(ew::POS_TR_TYPE) == TR_LINEAR_STOP {
        TrajectoryKind::LinearStop
    } else {
        TrajectoryKind::Stationary
    };
    Trajectory {
        kind,
        time_ms: int(ew::POS_TR_TIME),
        duration_ms: int(ew::POS_TR_DURATION),
        base: vec3(words, ew::POS_TR_BASE),
        delta: vec3(words, ew::POS_TR_DELTA),
    }
}
// ANCHOR_END: read_pos

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trajectory_survives_the_words() {
        let t = Trajectory {
            kind: TrajectoryKind::LinearStop,
            time_ms: 4050,
            duration_ms: 1200,
            base: [0.0, 0.0, 0.0],
            delta: [0.0, 0.0, 100.0],
        };
        let mut words = [Word::from_i32(0); 64];
        write_pos(&t, |i, w| words[i] = w);
        assert_eq!(read_pos(&words), t);
        let at = read_pos(&words).position_at(4650);
        assert!((at[2] - 60.0).abs() < 1e-3, "{at:?}");
    }

    #[test]
    fn a_kind_the_game_does_not_send_reads_back_at_rest() {
        let t = Trajectory::stationary([1.0, 2.0, 3.0]);
        let mut words = [Word::from_i32(0); 64];
        write_pos(&t, |i, w| words[i] = w);
        assert_eq!(read_pos(&words).position_at(99999), [1.0, 2.0, 3.0]);
    }
}
