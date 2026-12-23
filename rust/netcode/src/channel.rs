//! Sequencing on top of datagrams: every packet carries a number, a long
//! message is cut into fragments, and the receiver keeps only what is newer
//! than anything it has seen.
//!
//! Nothing here sends or receives. A [`Sending`] decides what the next
//! datagram holds, a [`Receiving`] decides what an arriving one means, and
//! the caller owns the sockets, the clock and the log.
//!
//! Wire layout, all little-endian: the sequence (top bit set on a fragment),
//! the sender's port if it is a client, a checksum of challenge and sequence
//! unless the peer speaks the old protocol, then for a fragment its start and
//! length in the message, then the bytes.
use alloc::vec::Vec;

use crate::message::{Framing, Reader};

/// Bytes of message in one fragment. A message this long is split, and its
/// last fragment is then empty, so the receiver can tell it ended.
pub const FRAGMENT_SIZE: usize = 1300;

const FRAGMENT_FLAG: u32 = 1 << 31;

/// What both sides of a connection agreed on.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    /// We are the client: our port goes in every packet we send.
    pub client: bool,
    /// Only the low 16 bits are sent.
    pub port: i32,
    pub challenge: i32,
    /// Packets carry the checksum. Peers on the old protocol send none.
    pub checksummed: bool,
}

impl Link {
    /// What a packet with this sequence has to carry to be believed.
    fn checksum(&self, sequence: i32) -> i32 {
        self.challenge ^ sequence.wrapping_mul(self.challenge)
    }

    fn header(&self, sequence: i32, fragmented: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        let flag = if fragmented { FRAGMENT_FLAG } else { 0 };
        out.extend_from_slice(&(sequence as u32 | flag).to_le_bytes());
        if self.client {
            out.extend_from_slice(&(self.port as u16).to_le_bytes());
        }
        if self.checksummed {
            out.extend_from_slice(&self.checksum(sequence).to_le_bytes());
        }
        out
    }
}

/// One packet to put on the wire.
#[derive(Debug)]
pub struct Datagram {
    pub bytes: Vec<u8>,
    /// The number it carries.
    pub sequence: i32,
    /// Start and length of the piece of message in it, for a fragment.
    pub fragment: Option<(usize, usize)>,
}

/// The sending side of one connection.
#[derive(Clone, Copy, Debug)]
pub struct Sending {
    /// The number of the next packet.
    pub sequence: i32,
    /// A long message is only partly sent.
    pub unfinished: bool,
    /// Where the next fragment starts.
    pub start: usize,
    /// Length of the long message.
    pub length: usize,
}

impl Sending {
    pub const fn new() -> Self {
        Self {
            sequence: 1,
            unfinished: false,
            start: 0,
            length: 0,
        }
    }

    /// Sends `message`; a long one is copied into `held` and only its first
    /// fragment is sent. [`Self::next_fragment`] sends the others, as often
    /// as the caller wants to space them. `held` holds at least as much as
    /// the longest message.
    pub fn emit(&mut self, link: &Link, message: &[u8], held: &mut [u8]) -> Datagram {
        self.start = 0;
        if message.len() >= FRAGMENT_SIZE {
            self.unfinished = true;
            self.length = message.len();
            held[..message.len()].copy_from_slice(message);
            return self.next_fragment(link, held);
        }
        let sequence = self.sequence;
        let mut bytes = link.header(sequence, false);
        self.sequence = sequence.wrapping_add(1);
        bytes.extend_from_slice(message);
        Datagram {
            bytes,
            sequence,
            fragment: None,
        }
    }

    /// The next piece of the long message in `held`.
    pub fn next_fragment(&mut self, link: &Link, held: &[u8]) -> Datagram {
        let sequence = self.sequence;
        let start = self.start;
        let length = FRAGMENT_SIZE.min(self.length - start);
        let mut bytes = link.header(sequence, true);
        bytes.extend_from_slice(&(start as u16).to_le_bytes());
        bytes.extend_from_slice(&(length as u16).to_le_bytes());
        bytes.extend_from_slice(&held[start..start + length]);
        self.start += length;
        // A piece of exactly FRAGMENT_SIZE that ends the message is followed
        // by an empty one.
        if self.start == self.length && length != FRAGMENT_SIZE {
            self.sequence = sequence.wrapping_add(1);
            self.unfinished = false;
        }
        Datagram {
            bytes,
            sequence,
            fragment: Some((start, length)),
        }
    }
}

impl Default for Sending {
    fn default() -> Self {
        Self::new()
    }
}

/// Why an arriving packet was not delivered, or that it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The checksum is wrong. Nothing is said about it.
    Spoofed,
    /// Not newer than the last delivered, a duplicate or a straggler.
    Stale,
    /// A fragment other than the one that continues the message.
    MissedFragment,
    /// A fragment that claims more than the packet or the buffer holds.
    BadFragment,
    /// A fragment, and more follow.
    Partial,
    /// The message complete is longer than the caller can take, so it is lost.
    TooLarge(usize),
    /// Read on from [`Arrival::position`] in the packet's own bytes.
    Whole,
    /// The last fragment came: the packet now holds the sequence number and
    /// then the whole message, and reading starts after the number.
    Assembled,
}

#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    pub verdict: Verdict,
    /// Sequence of the packet; zero if it could not be read that far.
    pub sequence: i32,
    /// Start and length in the message, for a fragment.
    pub fragment: Option<(i32, i32)>,
    /// How many packets were lost since the last delivered, if it is a
    /// stale packet then none.
    pub dropped: i32,
    /// New size of the packet's bytes; for [`Verdict::Assembled`] it changes.
    pub size: usize,
    /// Reading state after the header, to continue with.
    pub bit: usize,
    pub position: usize,
}

/// The receiving side of one connection.
#[derive(Clone, Copy, Debug, Default)]
pub struct Receiving {
    /// The newest packet delivered.
    pub sequence: i32,
    /// Packets lost before the one delivered last.
    pub dropped: i32,
    /// Sequence of the message being assembled.
    pub fragment_sequence: i32,
    /// How much of it is in `pieces`.
    pub fragment_length: usize,
}

impl Receiving {
    /// Judges `packet[..size]`. The bytes after the header are kept if it
    /// is a fragment, and the caller's buffer `packet` is rewritten if that
    /// completes the message.
    pub fn arrive(
        &mut self,
        link: &Link,
        packet: &mut [u8],
        size: usize,
        pieces: &mut [u8],
    ) -> Arrival {
        let size = size.min(packet.len());
        let mut input = Reader {
            data: &packet[..size],
            framing: Framing::Plain,
            bit: 0,
            position: 0,
        };
        // A packet too short for its header reads as -1, as it always did.
        let raw = input.long().unwrap_or(-1) as u32;
        let fragmented = raw & FRAGMENT_FLAG != 0;
        let sequence = (raw & !FRAGMENT_FLAG) as i32;
        let mut arrival = Arrival {
            verdict: Verdict::Whole,
            sequence,
            fragment: None,
            dropped: 0,
            size,
            bit: 0,
            position: 0,
        };
        if !link.client {
            input.short();
        }
        if link.checksummed && link.checksum(sequence) != input.long().unwrap_or(-1) {
            arrival.verdict = Verdict::Spoofed;
            return arrival;
        }
        let (mut start, mut length) = (0, 0);
        if fragmented {
            start = i32::from(input.short().unwrap_or(-1));
            length = i32::from(input.short().unwrap_or(-1));
            arrival.fragment = Some((start, length));
        }
        let (header_bit, header_position) = (input.bit, input.position);
        let payload_start = input.position;
        arrival.bit = header_bit;
        arrival.position = header_position;

        if sequence <= self.sequence {
            arrival.verdict = Verdict::Stale;
            return arrival;
        }
        self.dropped = sequence - (self.sequence + 1);
        arrival.dropped = self.dropped;

        if !fragmented {
            self.sequence = sequence;
            return arrival;
        }

        // Only the piece that continues the message is kept; a lost one is
        // waited for until it comes again.
        if sequence != self.fragment_sequence {
            self.fragment_sequence = sequence;
            self.fragment_length = 0;
        }
        if start != self.fragment_length as i32 {
            arrival.verdict = Verdict::MissedFragment;
            return arrival;
        }
        if length < 0
            || payload_start + length as usize > size
            || self.fragment_length + length as usize > pieces.len()
        {
            arrival.verdict = Verdict::BadFragment;
            return arrival;
        }
        let length = length as usize;
        pieces[self.fragment_length..self.fragment_length + length]
            .copy_from_slice(&packet[payload_start..payload_start + length]);
        self.fragment_length += length;
        if length == FRAGMENT_SIZE {
            arrival.verdict = Verdict::Partial;
            return arrival;
        }
        if self.fragment_length > packet.len() {
            arrival.verdict = Verdict::TooLarge(self.fragment_length);
            return arrival;
        }
        packet[..4].copy_from_slice(&(sequence as u32).to_le_bytes());
        packet[4..4 + self.fragment_length].copy_from_slice(&pieces[..self.fragment_length]);
        arrival.size = self.fragment_length + 4;
        arrival.bit = 32;
        arrival.position = 4;
        arrival.verdict = Verdict::Assembled;
        self.fragment_length = 0;
        self.sequence = sequence;
        arrival
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn link(client: bool, checksummed: bool) -> Link {
        Link {
            client,
            port: 0x1_2345,
            challenge: 0x5eed,
            checksummed,
        }
    }

    fn deliver(
        to: &mut Receiving,
        link: &Link,
        data: &Datagram,
        pieces: &mut [u8],
    ) -> (Arrival, Vec<u8>) {
        let mut packet = data.bytes.clone();
        packet.resize(20000, 0);
        let arrival = to.arrive(link, &mut packet, data.bytes.len(), pieces);
        packet.truncate(arrival.size);
        (arrival, packet)
    }

    #[test]
    fn whole_message_round_trip() {
        let mut held = vec![0; 16384];
        let mut pieces = vec![0; 16384];
        for client in [true, false] {
            for checksummed in [true, false] {
                let l = link(client, checksummed);
                // The receiver is the other side.
                let rl = Link {
                    client: !client,
                    ..l
                };
                let mut tx = Sending::new();
                let mut rx = Receiving::default();
                let d = tx.emit(&l, b"hello", &mut held);
                assert_eq!(d.sequence, 1);
                let (a, p) = deliver(&mut rx, &rl, &d, &mut pieces);
                assert_eq!(a.verdict, Verdict::Whole);
                assert_eq!(&p[a.position..], b"hello");
                assert_eq!(rx.sequence, 1);
                let (a, _) = deliver(&mut rx, &rl, &d, &mut pieces);
                assert_eq!(a.verdict, Verdict::Stale);
            }
        }
    }

    #[test]
    fn spoofed_packet_is_ignored() {
        let mut held = vec![0; 16384];
        let mut pieces = vec![0; 16384];
        let l = link(true, true);
        let rl = Link {
            client: false,
            challenge: 7,
            ..l
        };
        // The checksum of packet 1 is zero whatever the challenge is.
        let mut tx = Sending::new();
        let first = tx.emit(&l, b"x", &mut held);
        let second = tx.emit(&l, b"x", &mut held);
        let mut rx = Receiving::default();
        let (a, _) = deliver(&mut rx, &rl, &first, &mut pieces);
        assert_eq!(a.verdict, Verdict::Whole);
        let (a, _) = deliver(&mut rx, &rl, &second, &mut pieces);
        assert_eq!(a.verdict, Verdict::Spoofed);
        assert_eq!(rx.sequence, 1);
    }

    #[test]
    fn long_messages_fragment_and_end_with_an_empty_piece() {
        let mut held = vec![0; 16384];
        let mut pieces = vec![0; 16384];
        let l = link(false, true);
        let rl = Link { client: true, ..l };
        for length in [FRAGMENT_SIZE, FRAGMENT_SIZE + 1, 3 * FRAGMENT_SIZE, 5000] {
            let message: Vec<u8> = (0..length).map(|i| i as u8).collect();
            let mut tx = Sending::new();
            let mut rx = Receiving::default();
            let mut d = tx.emit(&l, &message, &mut held);
            let mut sent = 1;
            loop {
                let (a, p) = deliver(&mut rx, &rl, &d, &mut pieces);
                if tx.unfinished {
                    assert_eq!(a.verdict, Verdict::Partial);
                    d = tx.next_fragment(&l, &held);
                    sent += 1;
                } else {
                    assert_eq!(a.verdict, Verdict::Assembled);
                    assert_eq!(&p[4..], &message[..]);
                    assert_eq!((a.bit, a.position), (32, 4));
                    break;
                }
            }
            assert_eq!(sent, length / FRAGMENT_SIZE + 1);
            assert_eq!(tx.sequence, 2);
            assert_eq!(rx.sequence, 1);
        }
    }

    #[test]
    fn lost_fragment_waits_for_a_resend() {
        let mut held = vec![0; 16384];
        let mut pieces = vec![0; 16384];
        let l = link(false, false);
        let rl = Link { client: true, ..l };
        let message = vec![9u8; 2 * FRAGMENT_SIZE + 5];
        let mut tx = Sending::new();
        let mut rx = Receiving::default();
        let first = tx.emit(&l, &message, &mut held);
        let second = tx.next_fragment(&l, &held);
        let third = tx.next_fragment(&l, &held);
        let (a, _) = deliver(&mut rx, &rl, &second, &mut pieces);
        assert_eq!(a.verdict, Verdict::MissedFragment);
        assert_eq!(rx.sequence, 0);
        assert_eq!(rx.dropped, 0);
        deliver(&mut rx, &rl, &first, &mut pieces);
        deliver(&mut rx, &rl, &second, &mut pieces);
        let (a, _) = deliver(&mut rx, &rl, &third, &mut pieces);
        assert_eq!(a.verdict, Verdict::Assembled);
    }

    #[test]
    fn skipped_numbers_are_counted_as_dropped() {
        let mut held = vec![0; 16384];
        let mut pieces = vec![0; 16384];
        let l = link(true, true);
        let rl = Link { client: false, ..l };
        let mut tx = Sending::new();
        let mut rx = Receiving::default();
        tx.emit(&l, b"a", &mut held);
        tx.emit(&l, b"b", &mut held);
        let third = tx.emit(&l, b"c", &mut held);
        let (a, _) = deliver(&mut rx, &rl, &third, &mut pieces);
        assert_eq!((a.verdict, a.dropped), (Verdict::Whole, 2));
    }

    #[test]
    fn checksum_matches_the_stock_formula() {
        let l = link(true, true);
        assert_eq!(l.checksum(3), 0x5eed ^ (3 * 0x5eed));
    }
}
