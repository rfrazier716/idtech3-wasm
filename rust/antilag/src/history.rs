//! The history table: per slot, a ring of the newest `history_len`
//! timestamped samples, and the sandwich search over it.
//!
//! Sample shape: `S` is the game's own compact record of what a shot
//! is traced against, for example `{ origin, mins, maxs }` for a game
//! that traces hulls, or that plus angles and animation frame state for
//! a game with posed hitboxes. The crate never looks inside `S`; it
//! asks the game to blend two samples through [`Interpolate`] and, for
//! culling, to bound one through [`crate::Bounded`].
//!
//! Identity and discontinuities: every sample carries the game's
//! opaque `epoch` (a respawn counter, a teleport toggle, anything that
//! changes when the entity must not be blended with where it was). A
//! [`HistoryTable::record`] whose epoch differs from the slot's newest
//! sample starts the slot's history over at that sample, exactly as
//! [`HistoryTable::reset`] does, so the ring never holds two epochs and
//! the search can never interpolate across a teleport. `reset` is the
//! explicit form for games that track spawns rather than epochs.
//!
//! Time order: times compare by wrapping subtraction (`a` is before `b`
//! when `b.wrapping_sub(a) > 0`), as sync does, so a server whose
//! `i32` millisecond clock wraps keeps working. Within one epoch a
//! slot's samples are non-decreasing in time: recording at the newest
//! sample's time replaces it (a tick recorded twice), recording before
//! it is [`AntilagError::TimeWentBackwards`] and changes nothing.
//!
//! Sandwich semantics, for a slot with at least one sample:
//!
//! - a target time equal to a sample's time answers that sample as is
//!   ([`SampleKind::Exact`]), without calling `interpolate`;
//! - strictly between two adjacent samples answers
//!   `older.interpolate(&newer, frac)` with
//!   `frac = (target - older) as f32 / (newer - older) as f32`, the
//!   stock Unlagged arithmetic ([`SampleKind::Interpolated`]);
//! - before the oldest sample answers the oldest
//!   ([`SampleKind::ClampedOldest`]): after a reset that is where the
//!   entity has been since, and before that the ring holds nothing;
//! - after the newest answers the newest
//!   ([`SampleKind::ClampedNewest`]).
//!
//! A slot with no samples answers `None`. The kind comes back so a game
//! that would rather skip a clamped target than rewind it can.

use alloc::collections::{VecDeque, vec_deque};
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use crate::Vec3;
use crate::rewind::Saved;

/// How a game's history record blends between two samples.
///
/// Implementations should interpolate continuous fields (origins,
/// bounds, angles) with [`lerp`] or [`lerp_vec3`], which match the
/// client's `start + frac * (end - start)` so server and client
/// arithmetic agree bit for bit, and take discrete fields (animation
/// frame numbers, flags) from `self`, the older sample, as stock
/// Unlagged takes the older sample's mins and maxs. Angles that wrap
/// are the game's to unwrap before blending.
pub trait Interpolate: Clone {
    /// `self` at `frac == 0.0`, `later` at `frac == 1.0`; the crate
    /// only calls it with `0.0 < frac < 1.0`.
    fn interpolate(&self, later: &Self, frac: f32) -> Self;
}

/// `a + frac * (b - a)`, the client's interpolation arithmetic.
pub fn lerp(a: f32, b: f32, frac: f32) -> f32 {
    let _ = (a, b, frac);
    todo!("fill: a + frac * (b - a), this exact order")
}

/// [`lerp`] per component.
pub fn lerp_vec3(a: Vec3, b: Vec3, frac: f32) -> Vec3 {
    let _ = (a, b, frac);
    todo!("fill: lerp each of the three components")
}

/// One recorded sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample<S> {
    pub time_ms: i32,
    /// The game's discontinuity epoch when this sample was recorded.
    pub epoch: u32,
    pub state: S,
}

/// Which case of the sandwich search answered (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SampleKind {
    Exact,
    /// Between two samples, at this fraction (`0.0 < frac < 1.0`).
    Interpolated {
        frac: f32,
    },
    ClampedOldest,
    ClampedNewest,
}

/// The state a slot had at a target time, and how it was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampled<S> {
    pub state: S,
    pub kind: SampleKind,
}

/// Why a table operation refused, changing nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntilagError {
    /// The slot is at or past the table's slot count.
    SlotOutOfRange { slot: usize, slot_count: usize },
    /// A record within the slot's epoch is before its newest sample.
    TimeWentBackwards {
        slot: usize,
        newest_ms: i32,
        time_ms: i32,
    },
}

/// One slot's samples, oldest first; never longer than the table's
/// `history_len` and never holding two epochs.
// Scaffold: read only by fill bodies; the fill deletes this allow.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct Ring<S> {
    pub(crate) samples: VecDeque<Sample<S>>,
}

/// Per-slot history rings plus the rewind backup, all sized at
/// [`HistoryTable::new`]. Game-owned server state.
#[derive(Clone, Debug)]
pub struct HistoryTable<S> {
    pub(crate) history_len: usize,
    pub(crate) rings: Vec<Ring<S>>,
    /// Present-state backup of the rewind in progress, one entry per
    /// touched slot; empty between rewinds. Capacity `slot_count`, so a
    /// rewind never allocates.
    pub(crate) saved: Vec<Saved<S>>,
}

impl<S: Clone> HistoryTable<S> {
    /// A table of `slot_count` empty slots (stock: `MAX_CLIENTS`, or
    /// the server's client limit), each keeping the newest
    /// `history_len` samples (stock Unlagged keeps 17 at the server
    /// frame rate, Enemy Territory and Tremulous 10). The only
    /// allocation the crate makes.
    pub fn new(slot_count: usize, history_len: NonZeroUsize) -> Self {
        let history_len = history_len.get();
        let mut rings = Vec::with_capacity(slot_count);
        for _ in 0..slot_count {
            rings.push(Ring {
                samples: VecDeque::with_capacity(history_len),
            });
        }
        HistoryTable {
            history_len,
            rings,
            saved: Vec::with_capacity(slot_count),
        }
    }

    pub fn slot_count(&self) -> usize {
        self.rings.len()
    }

    pub fn history_len(&self) -> usize {
        self.history_len
    }

    /// Empties every slot (map change, shutdown). Capacity is kept.
    pub fn clear_all(&mut self) {
        todo!("fill: clear every ring, keep capacity")
    }

    /// Empties one slot (disconnect, death, the entity freed): it has
    /// no history and a rewind skips it until it is recorded again.
    pub fn clear(&mut self, slot: usize) -> Result<(), AntilagError> {
        let _ = slot;
        todo!("fill: bounds check, then clear that ring")
    }

    /// Appends a sample at the end of a tick. A different `epoch` from
    /// the slot's newest sample starts the history over at this sample;
    /// the same time as the newest replaces it; an earlier time within
    /// the epoch is an error. A full ring drops its oldest sample.
    pub fn record(
        &mut self,
        slot: usize,
        time_ms: i32,
        epoch: u32,
        state: S,
    ) -> Result<(), AntilagError> {
        let _ = (slot, time_ms, epoch, state);
        todo!(
            "fill: bounds check; epoch change restarts; equal time replaces newest; \
             wrapping-earlier time is TimeWentBackwards; full ring pops oldest"
        )
    }

    /// Drops the slot's history and starts it at this sample (spawn,
    /// respawn, teleport), whatever the time and epoch of what was
    /// there.
    pub fn reset(
        &mut self,
        slot: usize,
        time_ms: i32,
        epoch: u32,
        state: S,
    ) -> Result<(), AntilagError> {
        let _ = (slot, time_ms, epoch, state);
        todo!("fill: bounds check, clear the ring, push this sample")
    }

    /// The slot's samples, oldest first.
    pub fn samples(&self, slot: usize) -> Result<vec_deque::Iter<'_, Sample<S>>, AntilagError> {
        let _ = slot;
        todo!("fill: bounds check, iterate the ring oldest first")
    }

    /// The slot's newest sample.
    pub fn newest(&self, slot: usize) -> Result<Option<&Sample<S>>, AntilagError> {
        let _ = slot;
        todo!("fill: bounds check, back of the ring")
    }

    /// The slot's state at `target_time_ms` by the sandwich search in
    /// the module docs; `None` for a slot with no samples.
    pub fn sample_at(
        &self,
        slot: usize,
        target_time_ms: i32,
    ) -> Result<Option<Sampled<S>>, AntilagError>
    where
        S: Interpolate,
    {
        let _ = (slot, target_time_ms);
        todo!(
            "fill: bounds check; empty is None; wrapping-compare against oldest/newest for clamps; \
             scan for exact hit or adjacent pair and interpolate with the Unlagged frac"
        )
    }

    // Scaffold: called only by fill bodies; the fill deletes this allow.
    #[allow(dead_code)]
    pub(crate) fn check_slot(&self, slot: usize) -> Result<(), AntilagError> {
        let _ = slot;
        todo!("fill: SlotOutOfRange when slot >= slot_count")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: lerp"]
    fn lerp_matches_client_arithmetic_bit_for_bit() {
        // a + frac * (b - a) in that order, compared with to_bits on
        // values where (1 - frac) * a + frac * b rounds differently.
        todo!()
    }

    #[test]
    #[ignore = "fill: record/samples"]
    fn record_then_samples_round_trip_oldest_first() {
        todo!()
    }

    #[test]
    #[ignore = "fill: record"]
    fn full_ring_drops_oldest_sample() {
        todo!()
    }

    #[test]
    #[ignore = "fill: record"]
    fn record_at_newest_time_replaces_it() {
        todo!()
    }

    #[test]
    #[ignore = "fill: record"]
    fn record_before_newest_is_refused_and_changes_nothing() {
        todo!()
    }

    #[test]
    #[ignore = "fill: record"]
    fn record_with_new_epoch_restarts_history() {
        todo!()
    }

    #[test]
    #[ignore = "fill: reset"]
    fn reset_clears_history_and_starts_at_the_sample() {
        todo!()
    }

    #[test]
    #[ignore = "fill: clear/clear_all"]
    fn clear_and_clear_all_empty_slots_and_sample_at_answers_none() {
        todo!()
    }

    #[test]
    #[ignore = "fill: bounds"]
    fn every_operation_refuses_slot_out_of_range() {
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_at"]
    fn sample_at_exact_hit_returns_sample_without_interpolating() {
        // An Interpolate impl that counts calls proves zero calls.
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_at"]
    fn sample_at_midpoint_interpolates_with_unlagged_frac() {
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_at"]
    fn sample_at_before_oldest_clamps_to_oldest() {
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_at"]
    fn sample_at_after_newest_clamps_to_newest() {
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_at"]
    fn sample_at_never_interpolates_across_an_epoch_change() {
        // Record t=0,50 epoch 0, t=100 epoch 1: target 75 clamps to
        // the epoch-1 sample, never blends toward the epoch-0 place.
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_at"]
    fn sample_at_orders_times_across_i32_wrap() {
        todo!()
    }
}
