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
        let _ = (sequence, latest);
        todo!("fill: place latest[i] at sequence - latest.len() + i, newest N only")
    }

    /// Appends `event` and returns the sequence number it got,
    /// overwriting the event `N` sequences older.
    pub fn push(&mut self, event: E) -> u32 {
        let _ = event;
        todo!("fill: slot sequence % N, then sequence wrapping_add 1")
    }

    /// The sequence number the next push gets.
    pub fn sequence(&self) -> u32 {
        self.sequence
    }

    /// The event with sequence `seq` if the ring still holds it.
    pub fn get(&self, seq: u32) -> Option<E> {
        let _ = seq;
        todo!("fill: held iff sequence - seq in 1..=N (wrapping) and slot filled")
    }

    /// Events after `*cursor`, oldest first, each with its sequence;
    /// `*cursor` moves to [`Self::sequence`] immediately, so draining
    /// again yields nothing until the next push. Events the ring no
    /// longer holds are skipped and counted in [`Drain::missed`].
    pub fn drain_since(&self, cursor: &mut u32) -> Drain<'_, E, N> {
        let _ = cursor;
        todo!("fill: clamp start to sequence - N, count missed, cursor ahead => empty")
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
        let _ = (self.ring, self.next, self.end);
        todo!("fill: yield held events next..end, skipping empty slots")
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
    let _ = (predicted, authoritative);
    todo!("fill: walk authoritative's held sequences below predicted.sequence()")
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
        let _ = (self.predicted, self.authoritative, self.next, self.end);
        todo!("fill: next sequence held by both with differing events")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: PredictableEventRing"]
    fn push_assigns_consecutive_sequences_and_get_reads_back() {
        // Ring<u8, 4>: pushes 10, 11, 12 get sequences 0, 1, 2; get(0..3)
        // returns them; get(3) (not pushed yet) is None.
        todo!()
    }

    #[test]
    #[ignore = "fill: PredictableEventRing"]
    fn wrap_overwrites_oldest_and_get_forgets_it() {
        // Ring<u8, 4>: push 6 events; get(0) and get(1) are None,
        // get(2..6) are held.
        todo!()
    }

    #[test]
    #[ignore = "fill: PredictableEventRing"]
    fn sequence_wraps_past_u32_max() {
        // starting_at(u32::MAX - 1): three pushes get MAX-1, MAX, 0;
        // all three readable; drain from MAX-1 yields them in order.
        todo!()
    }

    #[test]
    #[ignore = "fill: drain_since"]
    fn drain_dedups_with_a_cursor() {
        // Push 2, drain (2 events), drain again (0), push 1, drain
        // (1 event, the new one). Each event comes out exactly once.
        todo!()
    }

    #[test]
    #[ignore = "fill: drain_since"]
    fn drain_reports_sequence_gap_when_reader_falls_behind() {
        // Ring<u8, 4>, cursor 0, push 7: drain yields sequences 3..7
        // and missed() == 3; cursor == 7.
        todo!()
    }

    #[test]
    #[ignore = "fill: drain_since"]
    fn cursor_ahead_of_ring_is_caught_up() {
        // Ring at sequence 2, cursor 10 (server reset): drain yields
        // nothing, missed() == 0, cursor == 2.
        todo!()
    }

    #[test]
    #[ignore = "fill: from_latest"]
    fn from_latest_rebuilds_authoritative_ring() {
        // from_latest(5, [a, b]) holds a at 3 and b at 4, nothing at
        // 2; from_latest with more than N events keeps the newest N.
        todo!()
    }

    #[test]
    #[ignore = "fill: mispredicted"]
    fn mispredicted_reports_only_differing_shared_sequences() {
        // Predicted ring<_, 16> at sequence 5 with events 0..5;
        // authoritative ring<_, 2> from_latest(6, [x4, e5]) where x4
        // differs from the predicted 4: yields only (4, x4); 5 is not
        // predicted yet and is not reported.
        todo!()
    }
}
