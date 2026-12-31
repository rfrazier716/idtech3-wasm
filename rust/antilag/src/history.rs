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
    a + frac * (b - a)
}

/// [`lerp`] per component.
pub fn lerp_vec3(a: Vec3, b: Vec3, frac: f32) -> Vec3 {
    [
        a[0] + frac * (b[0] - a[0]),
        a[1] + frac * (b[1] - a[1]),
        a[2] + frac * (b[2] - a[2]),
    ]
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
        for ring in &mut self.rings {
            ring.samples.clear();
        }
    }

    /// Empties one slot (disconnect, death, the entity freed): it has
    /// no history and a rewind skips it until it is recorded again.
    pub fn clear(&mut self, slot: usize) -> Result<(), AntilagError> {
        self.check_slot(slot)?;
        self.rings[slot].samples.clear();
        Ok(())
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
        self.check_slot(slot)?;
        let history_len = self.history_len;
        let ring = &mut self.rings[slot].samples;
        if let Some(newest) = ring.back() {
            if newest.epoch != epoch {
                ring.clear();
            } else if time_ms == newest.time_ms {
                ring.back_mut().expect("newest exists").state = state;
                return Ok(());
            } else if time_ms.wrapping_sub(newest.time_ms) < 0 {
                return Err(AntilagError::TimeWentBackwards {
                    slot,
                    newest_ms: newest.time_ms,
                    time_ms,
                });
            }
        }
        // Pop before pushing when full: pushing first would grow
        // the ring past the capacity allocated in `new`, and the
        // crate promises no allocation after construction.
        while ring.len() >= history_len {
            ring.pop_front();
        }
        ring.push_back(Sample {
            time_ms,
            epoch,
            state,
        });
        Ok(())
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
        self.check_slot(slot)?;
        let ring = &mut self.rings[slot].samples;
        ring.clear();
        ring.push_back(Sample {
            time_ms,
            epoch,
            state,
        });
        Ok(())
    }

    /// The slot's samples, oldest first.
    pub fn samples(&self, slot: usize) -> Result<vec_deque::Iter<'_, Sample<S>>, AntilagError> {
        self.check_slot(slot)?;
        Ok(self.rings[slot].samples.iter())
    }

    /// The slot's newest sample.
    pub fn newest(&self, slot: usize) -> Result<Option<&Sample<S>>, AntilagError> {
        self.check_slot(slot)?;
        Ok(self.rings[slot].samples.back())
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
        self.check_slot(slot)?;
        let ring = &self.rings[slot].samples;
        let (Some(oldest), Some(newest)) = (ring.front(), ring.back()) else {
            return Ok(None);
        };
        if oldest.time_ms.wrapping_sub(target_time_ms) > 0 {
            return Ok(Some(Sampled {
                state: oldest.state.clone(),
                kind: SampleKind::ClampedOldest,
            }));
        }
        if target_time_ms.wrapping_sub(newest.time_ms) > 0 {
            return Ok(Some(Sampled {
                state: newest.state.clone(),
                kind: SampleKind::ClampedNewest,
            }));
        }
        let mut older: Option<&Sample<S>> = None;
        for sample in ring.iter() {
            if sample.time_ms == target_time_ms {
                return Ok(Some(Sampled {
                    state: sample.state.clone(),
                    kind: SampleKind::Exact,
                }));
            }
            if let Some(older) = older
                && target_time_ms.wrapping_sub(older.time_ms) > 0
                && sample.time_ms.wrapping_sub(target_time_ms) > 0
            {
                let frac = target_time_ms.wrapping_sub(older.time_ms) as f32
                    / sample.time_ms.wrapping_sub(older.time_ms) as f32;
                return Ok(Some(Sampled {
                    state: older.state.interpolate(&sample.state, frac),
                    kind: SampleKind::Interpolated { frac },
                }));
            }
            older = Some(sample);
        }
        // The clamp checks above bound the target inside the ring, so
        // an exact or adjacent pair always answered. Keep a total
        // fallback rather than panicking if that reasoning ever breaks.
        Ok(Some(Sampled {
            state: newest.state.clone(),
            kind: SampleKind::ClampedNewest,
        }))
    }

    pub(crate) fn check_slot(&self, slot: usize) -> Result<(), AntilagError> {
        if slot >= self.rings.len() {
            return Err(AntilagError::SlotOutOfRange {
                slot,
                slot_count: self.rings.len(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;
    use core::num::NonZeroUsize;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct P(f32);

    impl Interpolate for P {
        fn interpolate(&self, later: &Self, frac: f32) -> Self {
            P(lerp(self.0, later.0, frac))
        }
    }

    fn table(slots: usize, len: usize) -> HistoryTable<P> {
        HistoryTable::new(slots, NonZeroUsize::new(len).unwrap())
    }

    fn times(table: &HistoryTable<P>, slot: usize) -> alloc::vec::Vec<i32> {
        table.samples(slot).unwrap().map(|s| s.time_ms).collect()
    }

    #[test]
    fn lerp_matches_client_arithmetic_bit_for_bit() {
        // a + frac * (b - a) in that order, compared with to_bits on
        // values where (1 - frac) * a + frac * b rounds differently.
        let cases = [
            (0.1f32, 0.3f32, 0.7f32),
            (1.0e8, 1.0, 0.5),
            (-1234.5, 987.25, 0.1),
            (0.0, 1.0, 0.25),
            (5.0, 5.0, 0.9),
        ];
        for (a, b, frac) in cases {
            assert_eq!(lerp(a, b, frac).to_bits(), (a + frac * (b - a)).to_bits());
        }
        assert_eq!(lerp(2.0, 6.0, 0.0).to_bits(), 2.0f32.to_bits());
        let v = lerp_vec3([0.1, 1.0e8, -3.0], [0.3, 1.0, 7.0], 0.7);
        assert_eq!(v[0].to_bits(), lerp(0.1, 0.3, 0.7).to_bits());
        assert_eq!(v[1].to_bits(), lerp(1.0e8, 1.0, 0.5 + 0.2).to_bits());
        assert_eq!(v[2], 4.0);
    }

    #[test]
    fn record_then_samples_round_trip_oldest_first() {
        let mut t = table(2, 4);
        t.record(1, 0, 0, P(0.0)).unwrap();
        t.record(1, 50, 0, P(5.0)).unwrap();
        t.record(1, 100, 0, P(10.0)).unwrap();
        assert_eq!(times(&t, 1), alloc::vec![0, 50, 100]);
        let states: alloc::vec::Vec<f32> = t.samples(1).unwrap().map(|s| s.state.0).collect();
        assert_eq!(states, alloc::vec![0.0, 5.0, 10.0]);
        assert_eq!(t.newest(1).unwrap().unwrap().time_ms, 100);
        assert!(t.samples(0).unwrap().next().is_none());
        assert!(t.newest(0).unwrap().is_none());
        assert_eq!(t.slot_count(), 2);
        assert_eq!(t.history_len(), 4);
    }

    #[test]
    fn full_ring_drops_oldest_sample() {
        let mut t = table(1, 3);
        for i in 0..6 {
            t.record(0, i * 50, 0, P(i as f32)).unwrap();
        }
        assert_eq!(times(&t, 0), alloc::vec![150, 200, 250]);
        let sampled = t.sample_at(0, 0).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::ClampedOldest);
        assert_eq!(sampled.state, P(3.0));
    }

    #[test]
    fn record_never_grows_ring_capacity() {
        // The crate promises allocation only in `new`: overflowing
        // a full ring must reuse its capacity, not reallocate.
        let mut t = table(2, 3);
        let capacities: alloc::vec::Vec<usize> =
            t.rings.iter().map(|ring| ring.samples.capacity()).collect();
        for slot in 0..2 {
            for i in 0..10 {
                t.record(slot, i * 50, 0, P(i as f32)).unwrap();
            }
        }
        for (ring, capacity) in t.rings.iter().zip(capacities) {
            assert_eq!(ring.samples.capacity(), capacity);
            assert_eq!(ring.samples.len(), 3);
        }
    }

    #[test]
    fn record_at_newest_time_replaces_it() {
        let mut t = table(1, 4);
        t.record(0, 0, 0, P(0.0)).unwrap();
        t.record(0, 50, 0, P(5.0)).unwrap();
        t.record(0, 50, 0, P(7.0)).unwrap();
        assert_eq!(times(&t, 0), alloc::vec![0, 50]);
        assert_eq!(t.newest(0).unwrap().unwrap().state, P(7.0));
    }

    #[test]
    fn record_before_newest_is_refused_and_changes_nothing() {
        let mut t = table(1, 4);
        t.record(0, 100, 0, P(10.0)).unwrap();
        let err = t.record(0, 50, 0, P(5.0)).unwrap_err();
        assert_eq!(
            err,
            AntilagError::TimeWentBackwards {
                slot: 0,
                newest_ms: 100,
                time_ms: 50
            }
        );
        assert_eq!(times(&t, 0), alloc::vec![100]);
        assert_eq!(t.newest(0).unwrap().unwrap().state, P(10.0));
    }

    #[test]
    fn record_with_new_epoch_restarts_history() {
        let mut t = table(1, 4);
        t.record(0, 0, 0, P(0.0)).unwrap();
        t.record(0, 50, 0, P(5.0)).unwrap();
        t.record(0, 100, 1, P(500.0)).unwrap();
        assert_eq!(times(&t, 0), alloc::vec![100]);
        assert_eq!(t.newest(0).unwrap().unwrap().epoch, 1);
        // Even an earlier time restarts when the epoch changes.
        t.record(0, 10, 2, P(900.0)).unwrap();
        assert_eq!(times(&t, 0), alloc::vec![10]);
    }

    #[test]
    fn reset_clears_history_and_starts_at_the_sample() {
        let mut t = table(1, 4);
        t.record(0, 0, 0, P(0.0)).unwrap();
        t.record(0, 50, 0, P(5.0)).unwrap();
        t.reset(0, 25, 7, P(500.0)).unwrap();
        assert_eq!(times(&t, 0), alloc::vec![25]);
        assert_eq!(t.newest(0).unwrap().unwrap().epoch, 7);
        t.record(0, 75, 7, P(505.0)).unwrap();
        assert_eq!(times(&t, 0), alloc::vec![25, 75]);
    }

    #[test]
    fn clear_and_clear_all_empty_slots_and_sample_at_answers_none() {
        let mut t = table(2, 4);
        t.record(0, 0, 0, P(0.0)).unwrap();
        t.record(1, 0, 0, P(1.0)).unwrap();
        t.clear(0).unwrap();
        assert!(t.sample_at(0, 0).unwrap().is_none());
        assert!(t.sample_at(1, 0).unwrap().is_some());
        t.clear_all();
        assert!(t.sample_at(1, 0).unwrap().is_none());
        // Recording again after a clear works, any epoch and time.
        t.record(1, -500, 3, P(9.0)).unwrap();
        assert_eq!(t.newest(1).unwrap().unwrap().state, P(9.0));
    }

    #[test]
    fn every_operation_refuses_slot_out_of_range() {
        let mut t = table(2, 4);
        let err = AntilagError::SlotOutOfRange {
            slot: 2,
            slot_count: 2,
        };
        assert_eq!(t.record(2, 0, 0, P(0.0)).unwrap_err(), err);
        assert_eq!(t.reset(2, 0, 0, P(0.0)).unwrap_err(), err);
        assert_eq!(t.clear(2).unwrap_err(), err);
        assert_eq!(t.samples(2).unwrap_err(), err);
        assert_eq!(t.newest(2).unwrap_err(), err);
        assert_eq!(t.sample_at(2, 0).unwrap_err(), err);
        assert_eq!(t.record(99, 0, 0, P(0.0)).unwrap_err().slot(), 99);
    }

    impl AntilagError {
        fn slot(&self) -> usize {
            match self {
                AntilagError::SlotOutOfRange { slot, .. } => *slot,
                AntilagError::TimeWentBackwards { slot, .. } => *slot,
            }
        }
    }

    #[derive(Clone, Debug)]
    struct Counted {
        v: f32,
        calls: Cell<u32>,
    }

    impl Interpolate for Counted {
        fn interpolate(&self, later: &Self, frac: f32) -> Self {
            self.calls.set(self.calls.get() + 1);
            Counted {
                v: lerp(self.v, later.v, frac),
                calls: Cell::new(0),
            }
        }
    }

    #[test]
    fn sample_at_exact_hit_returns_sample_without_interpolating() {
        // An Interpolate impl that counts calls proves zero calls.
        let mut t = HistoryTable::new(1, NonZeroUsize::new(4).unwrap());
        t.record(
            0,
            0,
            0,
            Counted {
                v: 0.0,
                calls: Cell::new(0),
            },
        )
        .unwrap();
        t.record(
            0,
            100,
            0,
            Counted {
                v: 10.0,
                calls: Cell::new(0),
            },
        )
        .unwrap();
        let sampled = t.sample_at(0, 100).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::Exact);
        assert_eq!(sampled.state.v, 10.0);
        assert_eq!(t.samples(0).unwrap().next().unwrap().state.calls.get(), 0);
        let sampled = t.sample_at(0, 0).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::Exact);
        assert_eq!(t.samples(0).unwrap().next().unwrap().state.calls.get(), 0);
    }

    #[test]
    fn sample_at_midpoint_interpolates_with_unlagged_frac() {
        let mut t = table(1, 4);
        t.record(0, 0, 0, P(0.0)).unwrap();
        t.record(0, 100, 0, P(10.0)).unwrap();
        t.record(0, 300, 0, P(50.0)).unwrap();
        let sampled = t.sample_at(0, 50).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::Interpolated { frac: 0.5 });
        assert_eq!(sampled.state, P(5.0));
        let sampled = t.sample_at(0, 150).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::Interpolated { frac: 0.25 });
        assert_eq!(sampled.state.0.to_bits(), lerp(10.0, 50.0, 0.25).to_bits());
    }

    #[test]
    fn sample_at_before_oldest_clamps_to_oldest() {
        let mut t = table(1, 4);
        t.record(0, 100, 0, P(10.0)).unwrap();
        t.record(0, 200, 0, P(20.0)).unwrap();
        let sampled = t.sample_at(0, -1000).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::ClampedOldest);
        assert_eq!(sampled.state, P(10.0));
    }

    #[test]
    fn sample_at_after_newest_clamps_to_newest() {
        let mut t = table(1, 4);
        t.record(0, 100, 0, P(10.0)).unwrap();
        t.record(0, 200, 0, P(20.0)).unwrap();
        let sampled = t.sample_at(0, 100_000).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::ClampedNewest);
        assert_eq!(sampled.state, P(20.0));
    }

    #[test]
    fn sample_at_never_interpolates_across_an_epoch_change() {
        // Record t=0,50 epoch 0, t=100 epoch 1: target 75 clamps to
        // the epoch-1 sample, never blends toward the epoch-0 place.
        let mut t = table(1, 4);
        t.record(0, 0, 0, P(0.0)).unwrap();
        t.record(0, 50, 0, P(5.0)).unwrap();
        t.record(0, 100, 1, P(500.0)).unwrap();
        let sampled = t.sample_at(0, 75).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::ClampedOldest);
        assert_eq!(sampled.state, P(500.0));
    }

    #[test]
    fn sample_at_orders_times_across_i32_wrap() {
        let mut t = table(1, 4);
        let base = i32::MAX - 50;
        t.record(0, base, 0, P(0.0)).unwrap();
        t.record(0, base.wrapping_add(100), 0, P(10.0)).unwrap();
        // Recording backwards across the wrap is still refused.
        assert!(matches!(
            t.record(0, base, 0, P(1.0)),
            Err(AntilagError::TimeWentBackwards { .. })
        ));
        let sampled = t.sample_at(0, base.wrapping_add(50)).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::Interpolated { frac: 0.5 });
        assert_eq!(sampled.state, P(5.0));
        let sampled = t.sample_at(0, base.wrapping_sub(10)).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::ClampedOldest);
        let sampled = t.sample_at(0, base.wrapping_add(200)).unwrap().unwrap();
        assert_eq!(sampled.kind, SampleKind::ClampedNewest);
    }
}
