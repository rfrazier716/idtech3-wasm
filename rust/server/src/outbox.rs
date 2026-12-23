//! The commands a client must run, in order, before any later snapshot:
//! prints, configstring changes, scores, `disconnect`. Each seat keeps the
//! last [`RELIABLE_WINDOW`] of them, found by sequence number, until the
//! client acknowledges them.
//!
//! The rules, as the stock server keeps them (`SV_AddServerCommand` in
//! `sv_main.c` is the reference):
//!
//! - a client not yet sent its gamestate is told nothing: the command is
//!   gone, not held, and its sequence does not move;
//! - otherwise the command takes the next sequence number; it is kept cut
//!   to [`KEPT_LENGTH`] bytes;
//! - the command that would leave exactly one more than the window
//!   unacknowledged is not kept and costs the client its seat, unless the
//!   client is already being dropped (its gamestate is lost), in which case
//!   it is only not kept. Either way the sequence has moved, so the one after
//!   it is past the edge and *is* kept, over an unacknowledged one (the drop
//!   relies on this to send its print and `disconnect`);
//! - a number reads whatever was last kept in its place in the window, which
//!   may be an older command; a seat never told anything reads empty.
//!
//! Who holds which sequence numbers is the caller's: the outbox only keeps
//! the texts, so the client host, the bot console and the snapshot writer
//! read the same ones.
use alloc::vec::Vec;

use crate::intake::RELIABLE_WINDOW;

/// The longest command kept, in bytes (`MAX_STRING_CHARS` less its
/// terminator).
pub const KEPT_LENGTH: usize = 1023;

const WINDOW: usize = RELIABLE_WINDOW as usize;

/// What the server knows of a client's place in the command stream.
#[derive(Clone, Copy, Debug)]
pub struct Stream {
    /// The client has its gamestate (`CS_PRIMED` or later).
    pub primed: bool,
    /// The last sequence number given out.
    pub sequence: i32,
    /// The last sequence number the client acknowledged.
    pub acknowledged: i32,
    /// The client is being dropped and has no gamestate any more.
    pub gamestate_lost: bool,
}

/// What became of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posted {
    /// The client has no gamestate yet; nothing changed.
    Unprimed,
    /// Kept under the new sequence number.
    Kept(i32),
    /// Not kept: the window is full and the client must be dropped. The
    /// sequence number moved to the one given.
    Overflow(i32),
    /// Not kept: the window is full but the client is already going. The
    /// sequence number moved to the one given.
    Lost(i32),
}

/// One seat's window: the text kept in each place. Places keep their
/// buffers, so a busy server stops allocating once each has held its
/// longest command.
type Window = [Vec<u8>; WINDOW];

/// Every seat's commands, by client slot.
#[derive(Default)]
pub struct Outbox {
    seats: Vec<Window>,
}

fn place(sequence: i32) -> usize {
    (sequence as u32 as usize) % WINDOW
}

impl Outbox {
    /// No seat told anything.
    pub fn new() -> Self {
        Self::default()
    }

    /// Slot `slot` was taken by someone new: it reads empty everywhere.
    pub fn clear(&mut self, slot: usize) {
        if let Some(window) = self.seats.get_mut(slot) {
            window.iter_mut().for_each(Vec::clear);
        }
    }

    /// Every slot reads empty (the client array was made anew).
    pub fn clear_all(&mut self) {
        self.seats.iter_mut().flatten().for_each(Vec::clear);
    }

    /// Gives `text` to the client in `slot`, whose stream stands at
    /// `stream`.
    pub fn post(&mut self, slot: usize, stream: Stream, text: &[u8]) -> Posted {
        if !stream.primed {
            return Posted::Unprimed;
        }
        let sequence = stream.sequence.wrapping_add(1);
        if sequence.wrapping_sub(stream.acknowledged) == RELIABLE_WINDOW + 1 {
            return if stream.gamestate_lost {
                Posted::Lost(sequence)
            } else {
                Posted::Overflow(sequence)
            };
        }
        if self.seats.len() <= slot {
            self.seats
                .resize_with(slot + 1, || core::array::from_fn(|_| Vec::new()));
        }
        let kept = &mut self.seats[slot][place(sequence)];
        kept.clear();
        kept.extend_from_slice(&text[..text.len().min(KEPT_LENGTH)]);
        Posted::Kept(sequence)
    }

    /// What the client in `slot` reads under `sequence`.
    pub fn read(&self, slot: usize, sequence: i32) -> &[u8] {
        self.seats
            .get(slot)
            .map_or(&[][..], |window| &window[place(sequence)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(sequence: i32, acknowledged: i32) -> Stream {
        Stream {
            primed: true,
            sequence,
            acknowledged,
            gamestate_lost: false,
        }
    }

    #[test]
    fn unprimed_client_is_told_nothing() {
        let mut out = Outbox::new();
        let s = Stream {
            primed: false,
            ..stream(0, 0)
        };
        assert_eq!(out.post(0, s, b"print \"hi\""), Posted::Unprimed);
        assert_eq!(out.read(0, 1), b"");
    }

    #[test]
    fn commands_take_the_next_number() {
        let mut out = Outbox::new();
        assert_eq!(out.post(3, stream(0, 0), b"cs 1 x"), Posted::Kept(1));
        assert_eq!(out.post(3, stream(1, 0), b"cs 2 y"), Posted::Kept(2));
        assert_eq!(out.read(3, 1), b"cs 1 x");
        assert_eq!(out.read(3, 2), b"cs 2 y");
        assert_eq!(out.read(2, 1), b"");
    }

    #[test]
    fn a_number_reads_what_was_last_kept_in_its_place() {
        let mut out = Outbox::new();
        out.post(0, stream(0, 0), b"one");
        assert_eq!(out.read(0, 1 + RELIABLE_WINDOW), b"one");
        out.post(0, stream(RELIABLE_WINDOW, RELIABLE_WINDOW), b"later");
        assert_eq!(out.read(0, 1), b"later");
    }

    #[test]
    fn the_window_overflows_at_one_past_it() {
        let mut out = Outbox::new();
        // 63 unacknowledged before: the 64th is kept.
        assert_eq!(out.post(0, stream(63, 0), b"a"), Posted::Kept(64));
        // 64 unacknowledged before: the 65th overflows and is not kept.
        out.post(0, stream(0, 0), b"oldest");
        assert_eq!(out.post(0, stream(64, 0), b"b"), Posted::Overflow(65));
        assert_eq!(out.read(0, 65), b"oldest");
    }

    #[test]
    fn a_client_being_dropped_only_loses_the_command() {
        let mut out = Outbox::new();
        let s = Stream {
            gamestate_lost: true,
            ..stream(64, 0)
        };
        assert_eq!(out.post(0, s, b"b"), Posted::Lost(65));
    }

    #[test]
    fn past_the_edge_overwrites_the_unacknowledged() {
        let mut out = Outbox::new();
        out.post(0, stream(0, 0), b"oldest");
        out.post(0, stream(1, 0), b"second");
        assert_eq!(out.post(0, stream(65, 0), b"newer"), Posted::Kept(66));
        assert_eq!(out.read(0, 2), b"newer");
    }

    #[test]
    fn numbers_wrap() {
        let mut out = Outbox::new();
        assert_eq!(
            out.post(0, stream(i32::MAX, i32::MAX - 3), b"w"),
            Posted::Kept(i32::MIN)
        );
        assert_eq!(out.read(0, i32::MIN), b"w");
        assert_eq!(
            out.post(0, stream(i32::MIN.wrapping_add(63), i32::MAX), b"x"),
            Posted::Overflow(i32::MIN.wrapping_add(64))
        );
    }

    #[test]
    fn long_commands_are_cut() {
        let mut out = Outbox::new();
        let text = [b'a'; 2000];
        out.post(0, stream(0, 0), &text);
        assert_eq!(out.read(0, 1).len(), KEPT_LENGTH);
    }

    #[test]
    fn a_cleared_seat_reads_empty() {
        let mut out = Outbox::new();
        out.post(0, stream(0, 0), b"a");
        out.post(1, stream(0, 0), b"b");
        out.clear(0);
        assert_eq!(out.read(0, 1), b"");
        assert_eq!(out.read(1, 1), b"b");
        out.clear_all();
        assert_eq!(out.read(1, 1), b"");
        out.clear(40);
    }
}
