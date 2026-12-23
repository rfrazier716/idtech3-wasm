//! The challenge book: which number the server hands an address that asks
//! to connect, and whether a connect quoting it is let in.
//!
//! The rules, as the stock server keeps them (`SV_GetChallenge`,
//! `SV_DirectConnect`, `SV_AuthorizeIpPacket` and `SV_DropClient` in
//! `sv_client.c` are the reference):
//!
//! - the book has 2048 entries; a request always takes the oldest entry
//!   (least recent request time, first such entry on ties, unused entries
//!   reading time 0), never the one its address already holds, so an
//!   address that asks again holds several entries;
//! - once an address is seen (unconnected) at or past the middle of the
//!   book, the search for the oldest entry stops there, so one address
//!   cannot evict the second half;
//! - a connect is let in when an entry for its address holds the number it
//!   quotes; a ping (time since the number was answered) outside the
//!   limits refuses it, except on the LAN, and a refused entry turns away
//!   every later connect quietly until the address asks again;
//! - a dropped client frees the first entry for its address.

use alloc::vec;
use alloc::vec::Vec;

/// Entries in the book.
pub const BOOK: usize = 2048;

/// Where the search for the oldest entry may stop once the asking address
/// is found: half the book.
pub const PER_ADDRESS: usize = BOOK / 2;

/// The kinds of address the book tells apart, numbered as the engine's.
pub mod kind {
    /// Loopback: every loopback address is the same peer.
    pub const LOOPBACK: u8 = 2;
    /// IPv4: four address bytes and the port.
    pub const IP: u8 = 4;
    /// IPv6: sixteen address bytes and the port.
    pub const IP6: u8 = 5;
}

/// Who asked: an address as the network layer gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    /// One of [`kind`]; other kinds (bot, bad, broadcast) never match.
    pub kind: u8,
    /// Address bytes; IPv4 uses the first four, the rest are zero.
    pub address: [u8; 16],
    /// Port as the network layer keeps it.
    pub port: u16,
    /// IPv6 link scope: where a reply goes, not who the peer is.
    pub scope: u32,
}

impl Peer {
    /// Whether two addresses are the same peer for the book.
    pub fn is(&self, other: &Peer) -> bool {
        if self.kind != other.kind {
            return false;
        }
        match self.kind {
            kind::LOOPBACK => true,
            kind::IP => self.address[..4] == other.address[..4] && self.port == other.port,
            kind::IP6 => self.address == other.address && self.port == other.port,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Entry {
    peer: Peer,
    number: i32,
    theirs: i32,
    asked: i32,
    answered: i32,
    refused: bool,
    connected: bool,
}

/// A request just booked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issued {
    /// The entry it took.
    pub entry: usize,
    /// The number the peer must quote.
    pub number: i32,
    /// Earliest request time among the address's unconnected entries seen,
    /// `i32::MAX` if none: how long it has waited on the authorize server.
    pub waiting_since: i32,
}

/// What an entry tells whoever answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    /// Who asked.
    pub peer: Peer,
    /// The server's number.
    pub number: i32,
    /// The number the peer sent with its request.
    pub theirs: i32,
}

/// The ping limits a connect is held to.
#[derive(Clone, Copy, Debug, Default)]
pub struct PingLimits {
    /// A LAN peer is never refused for its ping.
    pub lan: bool,
    /// Lowest ping let in; 0 for none.
    pub min: f32,
    /// Highest ping let in; 0 for none.
    pub max: f32,
}

/// Whether a connect is let in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// No entry for the address holds the number.
    Unknown,
    /// Already refused once; turned away without a word.
    Refused,
    /// Refused now: the ping is under the minimum. Entry and ping.
    TooLow(usize, i32),
    /// Refused now: the ping is over the maximum. Entry and ping.
    TooHigh(usize, i32),
    /// Let in. Entry and ping.
    Admitted(usize, i32),
}

/// The server's challenge book.
#[derive(Clone, Debug)]
pub struct Challenges {
    entries: Vec<Entry>,
}

impl Default for Challenges {
    fn default() -> Self {
        Self::new()
    }
}

impl Challenges {
    /// An empty book.
    pub fn new() -> Self {
        Self {
            entries: vec![Entry::default(); BOOK],
        }
    }

    /// Forgets every entry, as a server shutdown does.
    pub fn clear(&mut self) {
        self.entries.fill(Entry::default());
    }

    /// `peer` asks to connect at `now`, sending `theirs`; `fresh` is the
    /// random part of the number it is given.
    pub fn issue(&mut self, peer: Peer, theirs: i32, fresh: i32, now: i32) -> Issued {
        let mut oldest = 0;
        let mut oldest_time = i32::MAX;
        let mut waiting_since = i32::MAX;
        let mut found = false;
        for (i, e) in self.entries.iter().enumerate() {
            if !e.connected && peer.is(&e.peer) {
                found = true;
                waiting_since = waiting_since.min(e.asked);
            }
            if found && i >= PER_ADDRESS {
                break;
            }
            if e.asked < oldest_time {
                oldest_time = e.asked;
                oldest = i;
            }
        }
        let number = fresh ^ now;
        self.entries[oldest] = Entry {
            peer,
            number,
            theirs,
            asked: now,
            ..Entry::default()
        };
        Issued {
            entry: oldest,
            number,
            waiting_since,
        }
    }

    /// The number in `entry` was sent to its peer at `now`.
    pub fn answered(&mut self, entry: usize, now: i32) {
        if let Some(e) = self.entries.get_mut(entry) {
            e.answered = now;
        }
    }

    /// `peer` connects at `now` quoting `number`.
    pub fn admit(&mut self, peer: Peer, number: i32, now: i32, limits: PingLimits) -> Admission {
        let Some(i) = self
            .entries
            .iter()
            .position(|e| peer.is(&e.peer) && e.number == number)
        else {
            return Admission::Unknown;
        };
        let e = &mut self.entries[i];
        if e.refused {
            return Admission::Refused;
        }
        let ping = now.wrapping_sub(e.answered);
        if !limits.lan {
            // An int ping against a float setting, as the stock check.
            if limits.min != 0.0 && (ping as f32) < limits.min {
                e.refused = true;
                return Admission::TooLow(i, ping);
            }
            if limits.max != 0.0 && (ping as f32) > limits.max {
                e.refused = true;
                return Admission::TooHigh(i, ping);
            }
        }
        e.connected = true;
        Admission::Admitted(i, ping)
    }

    /// The authorize server replied at `now` about `number`: the first
    /// entry holding it is answered and, unless `keep`, forgotten.
    pub fn authorized(&mut self, number: i32, now: i32, keep: bool) -> Option<Ticket> {
        let e = self.entries.iter_mut().find(|e| e.number == number)?;
        e.answered = now;
        let ticket = Ticket {
            peer: e.peer,
            number: e.number,
            theirs: e.theirs,
        };
        if !keep {
            *e = Entry::default();
        }
        Some(ticket)
    }

    /// A client from `peer` left: its first entry is freed.
    pub fn forget(&mut self, peer: Peer) {
        if let Some(e) = self.entries.iter_mut().find(|e| peer.is(&e.peer)) {
            *e = Entry::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(last: u8, port: u16) -> Peer {
        let mut address = [0; 16];
        address[..4].copy_from_slice(&[10, 0, 0, last]);
        Peer {
            kind: kind::IP,
            address,
            port,
            scope: 0,
        }
    }

    const OPEN: PingLimits = PingLimits {
        lan: false,
        min: 0.0,
        max: 0.0,
    };

    #[test]
    fn address_equality() {
        let lo = |port| Peer {
            kind: kind::LOOPBACK,
            port,
            ..Peer::default()
        };
        assert!(lo(1).is(&lo(2)));
        assert!(ip(1, 5).is(&ip(1, 5)));
        assert!(!ip(1, 5).is(&ip(1, 6)));
        assert!(!ip(1, 5).is(&ip(2, 5)));
        let mut six = ip(1, 5);
        six.kind = kind::IP6;
        let mut other = six;
        other.address[15] = 1;
        assert!(!six.is(&other));
        other.address[15] = 0;
        other.scope = 9;
        assert!(six.is(&other));
        assert!(!six.is(&ip(1, 5)));
        let bot = Peer {
            kind: 1,
            ..Peer::default()
        };
        assert!(!bot.is(&bot));
        assert!(!Peer::default().is(&Peer::default()));
    }

    #[test]
    fn a_repeat_request_takes_a_new_entry() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 7, 0x1234_0000, 100);
        assert_eq!(a.entry, 0);
        assert_eq!(a.number, 0x1234_0000 ^ 100);
        assert_eq!(a.waiting_since, i32::MAX);
        let b = book.issue(ip(1, 5), 7, 0x55, 200);
        assert_eq!(b.entry, 1);
        assert_eq!(b.waiting_since, 100);
        // Both numbers are good.
        assert_eq!(
            book.admit(ip(1, 5), a.number, 300, OPEN),
            Admission::Admitted(0, 300)
        );
        assert_eq!(
            book.admit(ip(1, 5), b.number, 300, OPEN),
            Admission::Admitted(1, 300)
        );
    }

    #[test]
    fn at_time_zero_the_first_entry_is_taken_again() {
        let mut book = Challenges::new();
        assert_eq!(book.issue(ip(1, 5), 0, 1, 0).entry, 0);
        assert_eq!(book.issue(ip(2, 5), 0, 1, 0).entry, 0);
    }

    #[test]
    fn the_oldest_entry_is_evicted_first() {
        let mut book = Challenges::new();
        for t in 0..BOOK as i32 {
            book.issue(ip(9, t as u16), 0, 0, 1000 + t);
        }
        book.issue(ip(9, 3), 0, 0, 5000); // entry 0 renewed
        let next = book.issue(ip(1, 1), 0, 0, 6000);
        assert_eq!(next.entry, 1);
    }

    #[test]
    fn the_per_address_cap_stops_the_search() {
        let mut book = Challenges::new();
        for t in 0..BOOK as i32 {
            book.issue(ip(9, 1), 0, 0, 1000 + t);
        }
        // Make the second half the oldest; the address is seen at 1024, so
        // the oldest of the first half is taken.
        for (i, e) in book.entries.iter_mut().enumerate() {
            e.asked = if i >= PER_ADDRESS { 1 } else { 100 + i as i32 };
        }
        let got = book.issue(ip(9, 1), 0, 0, 9000);
        assert_eq!(got.entry, 0);
        assert_eq!(got.waiting_since, 100);
        // Another address searches the whole book.
        assert_eq!(book.issue(ip(8, 1), 0, 0, 9000).entry, PER_ADDRESS);
    }

    #[test]
    fn a_connected_entry_is_not_reused_nor_counted_as_waiting() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 0, 0, 10);
        assert!(matches!(
            book.admit(ip(1, 5), a.number, 20, OPEN),
            Admission::Admitted(0, _)
        ));
        let b = book.issue(ip(1, 5), 0, 3, 30);
        assert_eq!(b.entry, 1);
        assert_eq!(b.waiting_since, i32::MAX);
    }

    #[test]
    fn a_wrong_number_or_address_is_unknown() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 0, 0x77, 10);
        assert_eq!(
            book.admit(ip(1, 5), a.number + 1, 20, OPEN),
            Admission::Unknown
        );
        assert_eq!(book.admit(ip(1, 6), a.number, 20, OPEN), Admission::Unknown);
    }

    #[test]
    fn ping_limits_and_lan() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 0, 0x77, 10);
        book.answered(a.entry, 50);
        let low = PingLimits {
            lan: false,
            min: 100.5,
            max: 0.0,
        };
        assert_eq!(
            book.admit(ip(1, 5), a.number, 150, low),
            Admission::TooLow(0, 100)
        );
        let b = book.issue(ip(2, 5), 0, 0x99, 10);
        book.answered(b.entry, 50);
        let high = PingLimits {
            lan: false,
            min: 0.0,
            max: 99.5,
        };
        assert_eq!(
            book.admit(ip(2, 5), b.number, 150, high),
            Admission::TooHigh(1, 100)
        );
        let c = book.issue(ip(3, 5), 0, 0x11, 10);
        book.answered(c.entry, 50);
        let lan = PingLimits { lan: true, ..high };
        assert_eq!(
            book.admit(ip(3, 5), c.number, 150, lan),
            Admission::Admitted(2, 100)
        );
    }

    #[test]
    fn a_refusal_is_silent_until_asked_again() {
        let mut book = Challenges::new();
        let high = PingLimits {
            lan: false,
            min: 0.0,
            max: 10.0,
        };
        let a = book.issue(ip(1, 5), 0, 0x77, 10);
        assert!(matches!(
            book.admit(ip(1, 5), a.number, 500, high),
            Admission::TooHigh(..)
        ));
        assert_eq!(
            book.admit(ip(1, 5), a.number, 500, OPEN),
            Admission::Refused
        );
        let b = book.issue(ip(1, 5), 0, 0x78, 600);
        book.answered(b.entry, 600);
        assert!(matches!(
            book.admit(ip(1, 5), b.number, 605, high),
            Admission::Admitted(..)
        ));
    }

    #[test]
    fn a_drop_frees_the_first_match() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 0, 0x10, 10);
        let b = book.issue(ip(1, 5), 0, 0x20, 20);
        book.forget(ip(1, 5));
        assert_eq!(book.admit(ip(1, 5), a.number, 30, OPEN), Admission::Unknown);
        assert!(matches!(
            book.admit(ip(1, 5), b.number, 30, OPEN),
            Admission::Admitted(1, _)
        ));
        // The freed entry is the oldest again.
        assert_eq!(book.issue(ip(2, 5), 0, 0, 40).entry, 0);
    }

    #[test]
    fn authorize_lookup() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 42, 0x10, 10);
        let t = book.authorized(a.number, 70, true).unwrap();
        assert_eq!((t.peer, t.number, t.theirs), (ip(1, 5), a.number, 42));
        assert_eq!(
            book.admit(ip(1, 5), a.number, 100, OPEN),
            Admission::Admitted(0, 30)
        );
        let b = book.issue(ip(2, 5), 0, 0x30, 10);
        assert!(book.authorized(b.number, 70, false).is_some());
        assert_eq!(
            book.admit(ip(2, 5), b.number, 100, OPEN),
            Admission::Unknown
        );
        assert_eq!(book.authorized(0x5555, 70, true), None);
        // Unused entries hold number 0.
        assert_eq!(book.authorized(0, 70, true).map(|t| t.peer.kind), Some(0));
    }

    #[test]
    fn shutdown_forgets_everything() {
        let mut book = Challenges::new();
        let a = book.issue(ip(1, 5), 0, 0x10, 10);
        book.clear();
        assert_eq!(book.admit(ip(1, 5), a.number, 30, OPEN), Admission::Unknown);
    }
}
