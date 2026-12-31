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
//! acceptable, the prediction chain that produced that saved state is
//! trusted, so replay resumes from the newest saved state and a frame
//! costs only the commands built since the last frame. If
//! unacceptable, replay starts from the authoritative state and every
//! saved state is dropped.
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
    /// From the newest saved state, after command `cmd_number`; the
    /// authoritative state matched an older saved state acceptably.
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
        const { assert!(N > 0, "prediction buffer capacity must be positive") };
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
        mut step: Step,
        mut is_unacceptable_error: Bad,
        mut visible_error: Vis,
    ) -> Result<PredictionReport, E>
    where
        Step: FnMut(&mut S, &UserCmd) -> Result<(), E>,
        Bad: FnMut(&S, &S) -> bool,
        Vis: FnMut(&S, &S) -> Option<Vec3>,
    {
        let newest = snaps.current_cmd_number();
        let lo = if newest > N as i32 {
            newest - N as i32 + 1
        } else {
            1
        };
        // Held commands in the scan window, oldest first. The window
        // is the newest N commands; anything older cannot be replayed
        // into the saved ring anyway.
        let mut held: [Option<(i32, UserCmd)>; N] = [None; N];
        let mut held_len = 0usize;
        if newest >= 1 {
            for number in lo..=newest {
                if let Some(cmd) = snaps.usercmd(number) {
                    held[held_len] = Some((number, cmd));
                    held_len += 1;
                }
            }
        }
        let held = &held[..held_len];

        // Judge the cache against the authoritative state.
        let matched = self
            .saved
            .iter()
            .flatten()
            .filter(|saved| saved.cmd_time_ms == frame.auth_cmd_time_ms)
            .max_by_key(|saved| saved.cmd_number);
        let mut unacceptable = false;
        let mut start = ReplayStart::Authoritative;
        let mut state = authoritative.clone();
        let mut start_time_ms = frame.auth_cmd_time_ms;
        let mut start_cmd_number: Option<i32> = None;
        if let Some(matched) = matched {
            if is_unacceptable_error(&matched.state, authoritative) {
                unacceptable = true;
            } else if let Some(latest) = self
                .saved
                .iter()
                .flatten()
                .max_by_key(|saved| saved.cmd_number)
            {
                start = ReplayStart::Cached {
                    cmd_number: latest.cmd_number,
                };
                state = latest.state.clone();
                start_time_ms = latest.cmd_time_ms;
                start_cmd_number = Some(latest.cmd_number);
            }
        }

        // History is exhausted when commands after the start are no
        // longer all held: a gap between the start and the oldest
        // held command would silently skip steps.
        let after_start = |cmd: &UserCmd| cmd.server_time.wrapping_sub(start_time_ms) > 0;
        let history_exhausted = if newest < 1 {
            false
        } else if held.is_empty() {
            // Commands exist but none are held; only harmless when
            // the start is already at the newest command.
            start_cmd_number != Some(newest)
        } else if !held.iter().flatten().any(|(_, cmd)| after_start(cmd)) {
            false
        } else if let Some(cmd_number) = start_cmd_number {
            held[0].expect("held is non-empty").0 > cmd_number + 1
        } else {
            // Stock rule: exhausted only when the oldest held command
            // is already newer than the authoritative time (so
            // commands between them are missing) and it is not the
            // first command. An authoritative time that falls
            // between two held commands, or before the first, still
            // replays every held command after it.
            let (oldest_number, oldest_cmd) = held[0].expect("held is non-empty");
            oldest_number > 1 && after_start(&oldest_cmd)
        };

        let mut staged_saved: [Option<Saved<S>>; N] = if unacceptable || history_exhausted {
            core::array::from_fn(|_| None)
        } else {
            self.saved.clone()
        };
        let mut replayed = 0u32;
        if !history_exhausted && start == ReplayStart::Authoritative {
            // Record the authoritative state against its command, so
            // a later frame whose authoritative time has not moved
            // still matches the cache instead of replaying from it.
            if let Some((number, _)) = held
                .iter()
                .flatten()
                .find(|(_, cmd)| cmd.server_time == frame.auth_cmd_time_ms)
            {
                let slot = number.rem_euclid(N as i32) as usize;
                staged_saved[slot] = Some(Saved {
                    cmd_number: *number,
                    cmd_time_ms: frame.auth_cmd_time_ms,
                    state: authoritative.clone(),
                });
            }
        }
        if history_exhausted {
            start = ReplayStart::Authoritative;
            state = authoritative.clone();
        } else {
            for (number, cmd) in held.iter().flatten() {
                if !after_start(cmd) {
                    continue;
                }
                step(&mut state, cmd)?;
                replayed += 1;
                let slot = number.rem_euclid(N as i32) as usize;
                staged_saved[slot] = Some(Saved {
                    cmd_number: *number,
                    cmd_time_ms: cmd.server_time,
                    state: state.clone(),
                });
            }
        }

        // Fold the visible correction into the decayed residual. All
        // staging above is dropped on a step error, so the buffer is
        // unchanged then; this point is only reached on success.
        let new_error = match &self.predicted {
            Some(previous) => visible_error(previous, &state),
            None => None,
        };
        let (mut error_offset, mut error_time_ms) = (self.error_offset, self.error_time_ms);
        if let Some(error) = new_error {
            let residual = self.decayed_error(frame.error_time_ms, frame.decay);
            error_offset = [
                residual[0] + error[0],
                residual[1] + error[1],
                residual[2] + error[2],
            ];
            error_time_ms = frame.error_time_ms;
        }
        self.saved = staged_saved;
        self.predicted = Some(state);
        self.error_offset = error_offset;
        self.error_time_ms = error_time_ms;
        Ok(PredictionReport {
            start,
            replayed,
            unacceptable,
            history_exhausted,
            new_error,
        })
    }

    /// The latest prediction, `None` before the first `predict`.
    pub fn predicted(&self) -> Option<&S> {
        self.predicted.as_ref()
    }

    /// The recorded error decayed to `now_ms` by `decay` (add it to the
    /// rendered origin; it fades to zero).
    pub fn decayed_error(&self, now_ms: i32, decay: ErrorDecay) -> Vec3 {
        let t = now_ms.wrapping_sub(self.error_time_ms);
        let factor = match decay {
            ErrorDecay::None => 0.0,
            ErrorDecay::Linear { decay_ms } => {
                if decay_ms <= 0 {
                    0.0
                } else if t <= 0 {
                    1.0
                } else if t >= decay_ms {
                    0.0
                } else {
                    ((decay_ms - t) as f32) / (decay_ms as f32)
                }
            }
            ErrorDecay::Exponential { half_life_ms } => {
                if half_life_ms <= 0 {
                    0.0
                } else if t <= 0 {
                    1.0
                } else {
                    crate::math::exp2_nonpositive(-((t as f32) / (half_life_ms as f32)))
                }
            }
        };
        crate::math::scale(self.error_offset, factor)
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
    use super::{ErrorDecay, PredictionBuffer};

    fn buffer(error: [f32; 3], at_ms: i32) -> PredictionBuffer<i32> {
        let mut buffer = PredictionBuffer::new();
        buffer.error_offset = error;
        buffer.error_time_ms = at_ms;
        buffer
    }

    #[test]
    fn linear_decay_reaches_zero_at_decay_time() {
        let buffer = buffer([10.0, -4.0, 0.0], 1000);
        let decay = ErrorDecay::Linear { decay_ms: 100 };
        assert_eq!(buffer.decayed_error(1000, decay), [10.0, -4.0, 0.0]);
        assert_eq!(buffer.decayed_error(1050, decay), [5.0, -2.0, 0.0]);
        assert_eq!(buffer.decayed_error(1100, decay), [0.0; 3]);
        assert_eq!(buffer.decayed_error(5000, decay), [0.0; 3]);
        assert_eq!(buffer.decayed_error(900, decay), [10.0, -4.0, 0.0]);
    }

    #[test]
    fn exponential_decay_halves_each_half_life_and_converges() {
        let buffer = buffer([8.0, 0.0, 0.0], 1000);
        let decay = ErrorDecay::Exponential { half_life_ms: 50 };
        assert_eq!(buffer.decayed_error(1000, decay), [8.0, 0.0, 0.0]);
        assert!((buffer.decayed_error(1050, decay)[0] - 4.0).abs() < 1e-6);
        assert!((buffer.decayed_error(1100, decay)[0] - 2.0).abs() < 1e-6);
        let mut last = f32::INFINITY;
        for t in (1000..=3000).step_by(25) {
            let value = buffer.decayed_error(t, decay)[0];
            assert!(value <= last, "not monotonic at {t}");
            assert!(value >= 0.0);
            last = value;
        }
        assert!(buffer.decayed_error(3000, decay)[0] < 1e-6);
        assert_eq!(buffer.decayed_error(900, decay), [8.0, 0.0, 0.0]);
    }

    #[test]
    fn no_decay_and_nonpositive_parameters_drop_error() {
        let buffer = buffer([10.0, 0.0, 0.0], 1000);
        for decay in [
            ErrorDecay::None,
            ErrorDecay::Linear { decay_ms: 0 },
            ErrorDecay::Linear { decay_ms: -1 },
            ErrorDecay::Exponential { half_life_ms: 0 },
            ErrorDecay::Exponential { half_life_ms: -5 },
        ] {
            assert_eq!(buffer.decayed_error(1000, decay), [0.0; 3]);
            assert_eq!(buffer.decayed_error(1010, decay), [0.0; 3]);
        }
    }
}
