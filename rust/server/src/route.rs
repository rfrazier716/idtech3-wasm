//! Where a datagram arriving at the server goes: whether it is a
//! connectionless question or game traffic, which seat game traffic belongs
//! to, and which question a connectionless packet asks.
//!
//! The rules, as the stock server keeps them (`SV_PacketEvent` and
//! `SV_ConnectionlessPacket` in `sv_main.c` are the reference):
//!
//! - a packet of four bytes or more that starts with four `0xff` bytes is
//!   connectionless, whoever sent it;
//! - anything else is game traffic. Its bytes 4 and 5 (little endian) are
//!   the sender's qport; a packet too short to hold them reads as qport
//!   `0xffff`. It belongs to the first seat in use whose address matches
//!   the sender's without the port, and whose qport is the packet's. Two
//!   players behind one address are told apart by qport alone; the UDP
//!   port is not trusted, because address-translating routers change it,
//!   and a matching seat whose port differs takes the sender's port;
//! - addresses of a kind that has no network (bots, broadcast) never
//!   match, and each seat of the sender's own such kind that is compared
//!   draws one complaint on the console;
//! - traffic no seat claims is dropped;
//! - a connectionless packet whose raw bytes 4 to 10 read `connect`
//!   (exactly, in lower case; the test looks past the end of a shorter
//!   packet into whatever the receive buffer still holds) is Huffman
//!   compressed past byte 12;
//! - the question is its first word, in any case: `getstatus`, `getinfo`,
//!   `getchallenge`, `connect`, `ipAuthorize` (only in a build that talks
//!   to the id authorize server), `rcon` and `disconnect` (ignored: a
//!   client that just started a local server may still be saying goodbye
//!   to the old one). Anything else is a bad packet.

use crate::challenges::{Peer, kind};

/// A seat as routing sees it.
#[derive(Clone, Copy, Debug)]
pub struct Occupancy {
    pub in_use: bool,
    pub peer: Peer,
    /// The qport the seat connected with, as it read it (any number;
    /// one outside 0..=65535 is never matched).
    pub qport: i32,
}

/// Where a datagram goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// A connectionless question.
    Question,
    /// Game traffic for this seat; `new_port` is the sender's port when the
    /// seat's differs (the seat takes it).
    Seat { seat: usize, new_port: Option<u16> },
    /// Game traffic no seat claims; `complaints` seats of an address kind
    /// with no network were compared on the way.
    Nobody { complaints: usize },
}

const MARKER: [u8; 4] = [0xff; 4];

/// The qport a game packet carries.
fn qport(packet: &[u8]) -> u16 {
    match packet.get(4..6) {
        Some(&[lo, hi]) => u16::from_le_bytes([lo, hi]),
        _ => 0xffff,
    }
}

/// Where `packet` (the received bytes only) from `from` goes.
pub fn route(packet: &[u8], from: &Peer, seats: &[Occupancy]) -> Route {
    if packet.starts_with(&MARKER) {
        return Route::Question;
    }
    let qport = qport(packet);
    let mut complaints = 0;
    for (index, seat) in seats.iter().enumerate().filter(|(_, s)| s.in_use) {
        let theirs = &seat.peer;
        if theirs.kind != from.kind {
            continue;
        }
        let same = match from.kind {
            kind::LOOPBACK => true,
            kind::IP => theirs.address[..4] == from.address[..4],
            kind::IP6 => theirs.address == from.address,
            _ => {
                complaints += 1;
                false
            }
        };
        if same && seat.qport == i32::from(qport) {
            let new_port = (theirs.port != from.port).then_some(from.port);
            return Route::Seat {
                seat: index,
                new_port,
            };
        }
    }
    Route::Nobody { complaints }
}

/// Whether a connectionless packet's text is Huffman compressed. `buffer`
/// is the whole receive buffer, not only the bytes received.
///
/// Given only the bytes received (what [`crate::Lobby::packet`] takes), the
/// answer is the same: the stock decompression is a no-op at thirteen bytes
/// or fewer, so a shorter datagram never reads the stale bytes past its end
/// (E5, `Huff_Decompress` at `huffman.c:352`).
pub fn squeezed(buffer: &[u8]) -> bool {
    buffer.get(4..11) == Some(b"connect")
}

/// What a connectionless packet asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    Status,
    Info,
    Challenge,
    Connect,
    Authorize,
    Rcon,
    Goodbye,
    Bad,
}

/// The question a connectionless packet whose first word is `word` asks.
/// `authorizing` is whether this build talks to the authorize server.
pub fn question(word: &[u8], authorizing: bool) -> Question {
    const WORDS: [(&[u8], Question); 7] = [
        (b"getstatus", Question::Status),
        (b"getinfo", Question::Info),
        (b"getchallenge", Question::Challenge),
        (b"connect", Question::Connect),
        (b"ipAuthorize", Question::Authorize),
        (b"rcon", Question::Rcon),
        (b"disconnect", Question::Goodbye),
    ];
    WORDS
        .iter()
        .find(|(name, asked)| {
            name.eq_ignore_ascii_case(word) && (authorizing || *asked != Question::Authorize)
        })
        .map_or(Question::Bad, |&(_, asked)| asked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(a: [u8; 4], port: u16) -> Peer {
        let mut address = [0; 16];
        address[..4].copy_from_slice(&a);
        Peer {
            kind: kind::IP,
            address,
            port,
            scope: 0,
        }
    }

    fn seat(peer: Peer, qport: i32) -> Occupancy {
        Occupancy {
            in_use: true,
            peer,
            qport,
        }
    }

    fn game(qport: u16) -> [u8; 8] {
        let q = qport.to_le_bytes();
        [1, 0, 0, 0, q[0], q[1], 9, 9]
    }

    #[test]
    fn marker_means_question_even_from_a_seat() {
        let me = v4([10, 0, 0, 1], 27960);
        assert_eq!(route(&[0xff; 4], &me, &[seat(me, 0xffff)]), Route::Question);
        assert_ne!(route(&[0xff; 3], &me, &[]), Route::Question);
    }

    #[test]
    fn qport_tells_players_behind_one_address_apart() {
        let a = v4([10, 0, 0, 1], 1000);
        let seats = [seat(a, 7), seat(a, 8)];
        assert_eq!(
            route(&game(8), &a, &seats),
            Route::Seat {
                seat: 1,
                new_port: None
            }
        );
    }

    #[test]
    fn a_seat_qport_past_sixteen_bits_never_matches() {
        let a = v4([10, 0, 0, 1], 1000);
        let seats = [seat(a, 7 + 0x10000), seat(a, -1)];
        assert_eq!(route(&game(7), &a, &seats), Route::Nobody { complaints: 0 });
        assert_eq!(
            route(&game(0xffff), &a, &seats),
            Route::Nobody { complaints: 0 }
        );
    }

    #[test]
    fn translated_port_is_taken() {
        let a = v4([10, 0, 0, 1], 1000);
        let moved = v4([10, 0, 0, 1], 1001);
        assert_eq!(
            route(&game(7), &moved, &[seat(a, 7)]),
            Route::Seat {
                seat: 0,
                new_port: Some(1001)
            }
        );
    }

    #[test]
    fn short_packet_reads_qport_ffff_and_free_seats_are_skipped() {
        let a = v4([10, 0, 0, 1], 1000);
        let mut free = seat(a, 0xffff);
        free.in_use = false;
        assert_eq!(
            route(&[1, 2, 3, 4, 5], &a, &[free]),
            Route::Nobody { complaints: 0 }
        );
        assert_eq!(
            route(&[1, 2, 3, 4, 5], &a, &[free, seat(a, 0xffff)]),
            Route::Seat {
                seat: 1,
                new_port: None
            }
        );
    }

    #[test]
    fn kinds_without_a_network_complain_and_never_match() {
        let bot = Peer {
            kind: 1,
            ..Peer::default()
        };
        let broadcast = Peer { kind: 3, ..bot };
        let seats = [
            seat(bot, 0xffff),
            seat(broadcast, 0xffff),
            seat(bot, 0xffff),
        ];
        assert_eq!(route(&[1], &bot, &seats), Route::Nobody { complaints: 2 });
    }

    #[test]
    fn questions_ignore_case_and_authorize_is_optional() {
        assert_eq!(question(b"GETSTATUS", false), Question::Status);
        assert_eq!(question(b"ipauthorize", true), Question::Authorize);
        assert_eq!(question(b"ipAuthorize", false), Question::Bad);
        assert_eq!(question(b"connect2", true), Question::Bad);
        assert!(squeezed(b"\xff\xff\xff\xffconnect\0"));
        assert!(!squeezed(b"\xff\xff\xff\xffCONNECT \""));
        assert!(!squeezed(b"\xff\xff\xff\xffconnec"));
    }
}
