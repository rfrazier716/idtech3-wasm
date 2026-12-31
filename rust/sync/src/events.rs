//! Predictable events: a fixed ring of the last `N` events with a
//! wrapping sequence number, so each event fires once whether the
//! client predicted it, the server sent it, or both.
//!
//! The server pushes events into a ring in its player record and codes
//! the sequence and the newest events onto the wire itself; the client
//! rebuilds that authoritative ring from its decoded words with
//! [`PredictableEventRing::from_latest`], keeps its own predicted ring
//! that its prediction step pushes into, and drains both with cursors.
//!
//! Capacity and overflow: `N` is a power of two (checked at compile
//! time when a ring is built) so the slot index `seq % N` stays
//! continuous when the `u32` sequence wraps. A push always succeeds and
//! overwrites the event `N` sequences older; nothing blocks and nothing
//! allocates. A reader that falls more than `N` behind loses the
//! overwritten events, and [`Drain::missed`] says how many, so the game
//! decides whether a gap matters (stock clients log it and move on).
//!
//! Sequence order is wrapping: `a` is before `b` when
//! `b.wrapping_sub(a)` is in `1..=i32::MAX as u32`. A cursor "ahead"
//! of the ring (a map restart reset the server's sequence) is treated
//! as caught up.

/// The last `N` events and the sequence number the next push gets.
#[derive(Clone, Debug, PartialEq)]
pub struct PredictableEventRing<E: Copy, const N: usize> {
    slots: [Option<E>; N],
    sequence: u32,
}

impl<E: Copy, const N: usize> PredictableEventRing<E, N> {
    /// An empty ring whose next push gets sequence 0.
    pub fn new() -> Self {
        Self::starting_at(0)
    }

    /// An empty ring whose next push gets `sequence`. Every
    /// constructor goes through here, so a capacity that is not a
    /// power of two fails to compile.
    pub fn starting_at(sequence: u32) -> Self {
        const { assert!(N.is_power_of_two(), "ring capacity must be a power of two") };
        PredictableEventRing {
            slots: [None; N],
            sequence,
        }
    }

    /// The ring as the server's words describe it: next sequence
    /// `sequence`, and `latest` the newest events oldest first, so the
    /// last one has sequence `sequence - 1`. Only the newest `N` are
    /// kept when `latest` is longer; fewer than `N` leaves the older
    /// slots empty (`get` answers `None` for them).
    pub fn from_latest(sequence: u32, latest: &[E]) -> Self {
        let mut ring = Self::starting_at(sequence);
        let keep = latest.len().min(N);
        let first = sequence.wrapping_sub(keep as u32);
        for (i, event) in latest[latest.len() - keep..].iter().enumerate() {
            let seq = first.wrapping_add(i as u32);
            ring.slots[(seq as usize) % N] = Some(*event);
        }
        ring
    }

    /// Appends `event` and returns the sequence number it got,
    /// overwriting the event `N` sequences older.
    pub fn push(&mut self, event: E) -> u32 {
        let seq = self.sequence;
        self.slots[(seq as usize) % N] = Some(event);
        self.sequence = seq.wrapping_add(1);
        seq
    }

    /// The sequence number the next push gets.
    pub fn sequence(&self) -> u32 {
        self.sequence
    }

    /// The event with sequence `seq` if the ring still holds it.
    pub fn get(&self, seq: u32) -> Option<E> {
        let age = self.sequence.wrapping_sub(seq);
        if age == 0 || age > N as u32 {
            return None;
        }
        self.slots[(seq as usize) % N]
    }

    /// Events after `*cursor`, oldest first, each with its sequence;
    /// `*cursor` moves to [`Self::sequence`] immediately, so draining
    /// again yields nothing until the next push. Events the ring no
    /// longer holds are skipped and counted in [`Drain::missed`].
    pub fn drain_since(&self, cursor: &mut u32) -> Drain<'_, E, N> {
        let end = self.sequence;
        let behind = end.wrapping_sub(*cursor);
        let (next, missed) = if behind == 0 || behind > i32::MAX as u32 {
            // Caught up, or the cursor is ahead of the ring (a server
            // reset): nothing to drain and nothing counted missed.
            (end, 0)
        } else if behind > N as u32 {
            (end.wrapping_sub(N as u32), behind - N as u32)
        } else {
            (*cursor, 0)
        };
        *cursor = end;
        Drain {
            ring: self,
            next,
            end,
            missed,
        }
    }
}

impl<E: Copy, const N: usize> Default for PredictableEventRing<E, N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Events drained from a ring: `(sequence, event)` oldest first.
#[derive(Clone, Debug)]
pub struct Drain<'a, E: Copy, const N: usize> {
    ring: &'a PredictableEventRing<E, N>,
    next: u32,
    end: u32,
    missed: u32,
}

impl<E: Copy, const N: usize> Drain<'_, E, N> {
    /// How many events between the cursor and the oldest held one were
    /// overwritten before this drain (zero when the reader kept up).
    pub fn missed(&self) -> u32 {
        self.missed
    }
}

impl<E: Copy, const N: usize> Iterator for Drain<'_, E, N> {
    type Item = (u32, E);

    fn next(&mut self) -> Option<(u32, E)> {
        while self.next != self.end {
            let seq = self.next;
            self.next = seq.wrapping_add(1);
            if let Some(event) = self.ring.get(seq) {
                return Some((seq, event));
            }
        }
        None
    }
}

/// The authoritative events the client predicted differently: every
/// sequence both rings hold, below the predicted ring's
/// [`sequence`](PredictableEventRing::sequence), whose events differ,
/// as `(sequence, authoritative event)` oldest first. The game fires
/// these as corrections. Sequences the client has not predicted yet
/// are not reported (draining the authoritative ring covers them), and
/// neither are ones the predicted ring has already overwritten (there
/// is nothing left to compare; stock clients skip them the same way).
pub fn mispredicted<'a, E: Copy + PartialEq, const P: usize, const A: usize>(
    predicted: &'a PredictableEventRing<E, P>,
    authoritative: &'a PredictableEventRing<E, A>,
) -> Mispredicted<'a, E, P, A> {
    Mispredicted {
        predicted,
        authoritative,
        next: authoritative.sequence().wrapping_sub(A as u32),
        end: authoritative.sequence(),
    }
}

/// Iterator returned by [`mispredicted`].
#[derive(Clone, Debug)]
pub struct Mispredicted<'a, E: Copy, const P: usize, const A: usize> {
    predicted: &'a PredictableEventRing<E, P>,
    authoritative: &'a PredictableEventRing<E, A>,
    next: u32,
    end: u32,
}

impl<E: Copy + PartialEq, const P: usize, const A: usize> Iterator for Mispredicted<'_, E, P, A> {
    type Item = (u32, E);

    fn next(&mut self) -> Option<(u32, E)> {
        // A sequence both rings hold is below the predicted sequence
        // by construction of `get`; sequences the client has not
        // predicted yet, or has overwritten, answer `None` there.
        while self.next != self.end {
            let seq = self.next;
            self.next = seq.wrapping_add(1);
            if let (Some(mine), Some(theirs)) =
                (self.predicted.get(seq), self.authoritative.get(seq))
                && mine != theirs
            {
                return Some((seq, theirs));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use alloc::vec;
    use alloc::vec::Vec;

    use super::{PredictableEventRing, mispredicted};

    #[test]
    fn push_assigns_consecutive_sequences_and_get_reads_back() {
        let mut ring = PredictableEventRing::<u8, 4>::new();
        assert_eq!(ring.push(10), 0);
        assert_eq!(ring.push(11), 1);
        assert_eq!(ring.push(12), 2);
        assert_eq!(ring.sequence(), 3);
        assert_eq!(ring.get(0), Some(10));
        assert_eq!(ring.get(1), Some(11));
        assert_eq!(ring.get(2), Some(12));
        assert_eq!(ring.get(3), None);
    }

    #[test]
    fn wrap_overwrites_oldest_and_get_forgets_it() {
        let mut ring = PredictableEventRing::<u8, 4>::new();
        for i in 0..6u8 {
            ring.push(i);
        }
        assert_eq!(ring.get(0), None);
        assert_eq!(ring.get(1), None);
        for seq in 2..6u32 {
            assert_eq!(ring.get(seq), Some(seq as u8));
        }
    }

    #[test]
    fn sequence_wraps_past_u32_max() {
        let mut ring = PredictableEventRing::<u8, 4>::starting_at(u32::MAX - 1);
        assert_eq!(ring.push(1), u32::MAX - 1);
        assert_eq!(ring.push(2), u32::MAX);
        assert_eq!(ring.push(3), 0);
        assert_eq!(ring.sequence(), 1);
        assert_eq!(ring.get(u32::MAX - 1), Some(1));
        assert_eq!(ring.get(u32::MAX), Some(2));
        assert_eq!(ring.get(0), Some(3));
        let mut cursor = u32::MAX - 1;
        let drained: Vec<_> = ring.drain_since(&mut cursor).collect();
        assert_eq!(drained, vec![(u32::MAX - 1, 1), (u32::MAX, 2), (0, 3)]);
        assert_eq!(cursor, 1);
    }

    #[test]
    fn drain_dedups_with_a_cursor() {
        let mut ring = PredictableEventRing::<u8, 4>::new();
        let mut cursor = 0;
        ring.push(10);
        ring.push(11);
        assert_eq!(
            ring.drain_since(&mut cursor).collect::<Vec<_>>(),
            vec![(0, 10), (1, 11)]
        );
        assert_eq!(ring.drain_since(&mut cursor).count(), 0);
        ring.push(12);
        let drain = ring.drain_since(&mut cursor);
        assert_eq!(drain.missed(), 0);
        assert_eq!(drain.collect::<Vec<_>>(), vec![(2, 12)]);
    }

    #[test]
    fn drain_reports_sequence_gap_when_reader_falls_behind() {
        let mut ring = PredictableEventRing::<u8, 4>::new();
        for i in 0..7u8 {
            ring.push(i);
        }
        let mut cursor = 0;
        let drain = ring.drain_since(&mut cursor);
        assert_eq!(drain.missed(), 3);
        assert_eq!(
            drain.collect::<Vec<_>>(),
            vec![(3, 3), (4, 4), (5, 5), (6, 6)]
        );
        assert_eq!(cursor, 7);
    }

    #[test]
    fn cursor_ahead_of_ring_is_caught_up() {
        let mut ring = PredictableEventRing::<u8, 4>::new();
        ring.push(1);
        ring.push(2);
        let mut cursor = 10;
        let drain = ring.drain_since(&mut cursor);
        assert_eq!(drain.missed(), 0);
        assert_eq!(drain.count(), 0);
        assert_eq!(cursor, 2);
    }

    #[test]
    fn from_latest_rebuilds_authoritative_ring() {
        let ring = PredictableEventRing::<u8, 4>::from_latest(5, &[30, 40]);
        assert_eq!(ring.sequence(), 5);
        assert_eq!(ring.get(2), None);
        assert_eq!(ring.get(3), Some(30));
        assert_eq!(ring.get(4), Some(40));
        assert_eq!(ring.get(5), None);
        let ring = PredictableEventRing::<u8, 2>::from_latest(6, &[1, 2, 3, 4]);
        assert_eq!(ring.get(3), None);
        assert_eq!(ring.get(4), Some(3));
        assert_eq!(ring.get(5), Some(4));
        // Wrapping sequence: latest events straddle u32::MAX.
        let ring = PredictableEventRing::<u8, 4>::from_latest(1, &[7, 8]);
        assert_eq!(ring.get(u32::MAX), Some(7));
        assert_eq!(ring.get(0), Some(8));
    }

    #[test]
    fn mispredicted_reports_only_differing_shared_sequences() {
        let mut predicted = PredictableEventRing::<u8, 16>::new();
        for i in 0..5u8 {
            predicted.push(i);
        }
        // Authoritative holds 4 (different) and 5 (not predicted yet).
        let authoritative = PredictableEventRing::<u8, 2>::from_latest(6, &[99, 5]);
        assert_eq!(
            mispredicted(&predicted, &authoritative).collect::<Vec<_>>(),
            vec![(4, 99)]
        );
        // Agreement yields nothing.
        let authoritative = PredictableEventRing::<u8, 2>::from_latest(5, &[3, 4]);
        assert_eq!(mispredicted(&predicted, &authoritative).count(), 0);
    }
}
