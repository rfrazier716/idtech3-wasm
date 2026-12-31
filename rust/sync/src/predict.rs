//! Client prediction replay: run the usercmds the server has not
//! acknowledged yet over the last authoritative state, through the
//! game's own step, and keep the visible correction smooth.
//!
//! State genericity: the buffer is generic over the game's predicted
//! state `S`, whatever struct the game decodes from its player words
//! (or a vehicle's entity words; a game predicting two things keeps
//! two buffers). The crate never looks inside `S`. The game supplies:
//!
//! - `step: FnMut(&mut S, &UserCmd) -> Result<(), E>`, which advances
//!   the state to `cmd.server_time` (usually movement primitives plus
//!   the game's rules). An `Err` stops replay and leaves the buffer as
//!   it was.
//! - `is_unacceptable_error: FnMut(&S, &S) -> bool`, given the state
//!   this buffer predicted for the authoritative command time and the
//!   authoritative state itself: `true` throws the cached prediction
//!   away (stock `IsUnacceptableError`).
//! - `visible_error: FnMut(&S, &S) -> Option<Vec3>`, given last call's
//!   predicted state and this call's: the displacement the player
//!   would see as a pop, or `None` for none (no error, under the game's
//!   threshold, or a teleport the game does not want smoothed). The
//!   crate decays it; the game adds [`PredictionBuffer::decayed_error`]
//!   to its view origin.
//!
//! Saved-state cache: after each replayed command the buffer saves
//! `(cmd number, cmd server time, state)` in a ring of `N` (default
//! 64, stock `CMD_BACKUP`; at most the host's usercmd history is
//! useful). When a new authoritative state arrives and a saved state
//! has its command time, the game's predicate compares the two; if
//! acceptable, replay resumes from the saved state after that command
//! instead of from the authoritative one, so a frame costs only the
//! commands built since the last frame. If unacceptable, replay starts
//! from the authoritative state and every saved state is dropped.
//!
//! Known gap: a step that collides with the world needs a client
//! trace capability `contracts::SessionCtx` does not have. The step is
//! the game's closure either way; this crate does not invent the
//! capability.

use crate::{Snapshots, UserCmd, Vec3};

/// How the visible prediction error fades.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ErrorDecay {
    /// No smoothing: the error is dropped at once.
    None,
    /// Stock: scale by `(decay_ms - t) / decay_ms`, clamped to
    /// `0.0..=1.0`, where `t` is the time since the error was
    /// recorded (negative `t` counts as zero). `decay_ms <= 0` is
    /// [`ErrorDecay::None`].
    Linear { decay_ms: i32 },
    /// Scale by `2^(-t / half_life_ms)` through
    /// [`crate::math::exp2_nonpositive`]. `half_life_ms <= 0` is
    /// [`ErrorDecay::None`].
    Exponential { half_life_ms: i32 },
}

/// The per-frame inputs of [`PredictionBuffer::predict`] that are
/// plain values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredictFrame {
    /// The authoritative state's command time (stock
    /// `ps->commandTime`; the game decodes it from its words).
    pub auth_cmd_time_ms: i32,
    /// The time a new visible error is stamped with (stock uses the
    /// previous frame's client time).
    pub error_time_ms: i32,
    /// How the error recorded so far has decayed when a new one is
    /// added to it.
    pub decay: ErrorDecay,
}

/// Where a replay started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayStart {
    /// From the authoritative state: no saved state had its command
    /// time, or the game judged the saved one unacceptable.
    Authoritative,
    /// From the saved state after command `cmd_number`.
    Cached { cmd_number: i32 },
}

/// What one [`PredictionBuffer::predict`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredictionReport {
    pub start: ReplayStart,
    /// Commands run through `step` this call.
    pub replayed: u32,
    /// The game's predicate rejected the saved state (the cache was
    /// dropped and replay snapped to the authoritative state).
    pub unacceptable: bool,
    /// The host no longer holds every command after the authoritative
    /// time (stock "exceeded PACKET_BACKUP"): the predicted state is
    /// the authoritative one, unreplayed.
    pub history_exhausted: bool,
    /// The displacement `visible_error` reported this call, before
    /// decay was folded in.
    pub new_error: Option<Vec3>,
}

/// One saved prediction: the state after command `cmd_number`.
#[derive(Clone, Debug, PartialEq)]
struct Saved<S> {
    cmd_number: i32,
    cmd_time_ms: i32,
    state: S,
}

/// A client's prediction of one state `S`, with up to `N` saved states.
/// Game-owned session state.
#[derive(Clone, Debug)]
pub struct PredictionBuffer<S, const N: usize = 64> {
    saved: [Option<Saved<S>>; N],
    predicted: Option<S>,
    error_offset: Vec3,
    error_time_ms: i32,
}

impl<S: Clone, const N: usize> PredictionBuffer<S, N> {
    /// A buffer that has predicted nothing.
    pub fn new() -> Self {
        PredictionBuffer {
            saved: core::array::from_fn(|_| None),
            predicted: None,
            error_offset: [0.0; 3],
            error_time_ms: 0,
        }
    }

    /// Predicts `S` at the host's newest usercmd: picks the start
    /// (cache or authoritative, per the module docs), replays every
    /// held command from `Snapshots::current_cmd_number() - N + 1` up
    /// to the newest whose `server_time` is after the start's command
    /// time, saves each result, then asks `visible_error` about last
    /// call's prediction against this one and adds its answer to the
    /// decayed error. The first call has no previous prediction and
    /// records no error.
    ///
    /// On `Err` from `step`, the predicted state, saved states and
    /// error are exactly as before the call.
    pub fn predict<E, Step, Bad, Vis>(
        &mut self,
        authoritative: &S,
        frame: PredictFrame,
        snaps: &mut dyn Snapshots,
        step: Step,
        is_unacceptable_error: Bad,
        visible_error: Vis,
    ) -> Result<PredictionReport, E>
    where
        Step: FnMut(&mut S, &UserCmd) -> Result<(), E>,
        Bad: FnMut(&S, &S) -> bool,
        Vis: FnMut(&S, &S) -> Option<Vec3>,
    {
        let _ = (
            authoritative,
            frame,
            snaps,
            step,
            is_unacceptable_error,
            visible_error,
            &self.saved,
        );
        todo!(
            "fill: find saved by auth time, judge, replay unacknowledged cmds on a staged \
             copy, stage saves, fold visible error with decay, commit on Ok"
        )
    }

    /// The latest prediction, `None` before the first `predict`.
    pub fn predicted(&self) -> Option<&S> {
        self.predicted.as_ref()
    }

    /// The recorded error decayed to `now_ms` by `decay` (add it to the
    /// rendered origin; it fades to zero).
    pub fn decayed_error(&self, now_ms: i32, decay: ErrorDecay) -> Vec3 {
        let _ = (now_ms, decay);
        todo!("fill: factor from decay and now - error_time, scale error_offset")
    }

    /// The error as last recorded, undecayed, and its time.
    pub fn error(&self) -> (Vec3, i32) {
        (self.error_offset, self.error_time_ms)
    }

    /// Forgets every saved state, the prediction and the error (a map
    /// restart, a follow-camera switch, or session end).
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

impl<S: Clone, const N: usize> Default for PredictionBuffer<S, N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    // Decay arithmetic needs no snapshots; replay cases are in
    // tests/game_consumer.rs over a fake `Snapshots`.

    #[test]
    #[ignore = "fill: decayed_error"]
    fn linear_decay_reaches_zero_at_decay_time() {
        // error [10, 0, 0] at 1000, Linear 100: at 1000 -> 10, at 1050
        // -> 5, at 1100 and later -> 0, at 900 (before) -> 10.
        todo!()
    }

    #[test]
    #[ignore = "fill: decayed_error"]
    fn exponential_decay_halves_each_half_life_and_converges() {
        // error [8, 0, 0], half life 50: at +50 -> 4, +100 -> 2; is
        // monotonic non-increasing and below 1e-6 by +2000.
        todo!()
    }

    #[test]
    #[ignore = "fill: decayed_error"]
    fn no_decay_and_nonpositive_parameters_drop_error() {
        // ErrorDecay::None, Linear { 0 }, Exponential { -5 } give [0; 3]
        // at any time.
        todo!()
    }
}
