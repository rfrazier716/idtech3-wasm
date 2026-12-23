//! The operator's kicks: which seats `kick`, `kickall`, `kickbots` and
//! `kicknum` (alias `clientkick`) drop.
//!
//! - `kickall` drops every occupied seat except the host's own (the loopback
//!   client);
//! - `kickbots` drops every occupied seat that holds a bot;
//! - `kick <handle>` drops the seat the handle names (see [`by_handle`]),
//!   unless that is the host's, which is refused. A handle that names no one
//!   is reported, and then still gets a second reading: `all` and `allbots`
//!   (any case) mean what `kickall` and `kickbots` mean. A player who is
//!   actually called `all` is dropped alone, the keyword never reached;
//! - `kicknum <n>` drops seat `n` unless that is the host's, which is refused.
//!   The number has already been read and checked against the occupied seats
//!   by the seat lookup; a seat that is out of range or empty names no one.

use crate::seats::by_handle;
use alloc::vec::Vec;

/// What the operator typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kick<'a> {
    /// `kick <handle>`
    Handle(&'a [u8]),
    /// `kickall`
    Everyone,
    /// `kickbots`
    Bots,
    /// `kicknum <n>` / `clientkick <n>`
    Seat(usize),
}

/// How a seat's client is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// The host's own client.
    Host,
    Bot,
    Other,
}

/// An occupied seat: its name and how it is reached.
pub type Seat<'a> = (&'a [u8], Link);

/// What a kick does.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Kicked {
    /// Seats to drop, lowest first.
    pub drop: Vec<usize>,
    /// The handle named no one: the operator is told so.
    pub unknown: bool,
    /// The handle named the host's own seat: refused, the operator is told.
    pub host: bool,
}

fn sweep(seats: &[Option<Seat<'_>>], wanted: impl Fn(Link) -> bool) -> Vec<usize> {
    seats
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.filter(|&(_, link)| wanted(link)).map(|_| i))
        .collect()
}

/// Drops one occupied seat, or refuses when it is the host's.
fn one(seat: usize, seats: &[Option<Seat<'_>>]) -> Kicked {
    if seats[seat].is_some_and(|(_, l)| l == Link::Host) {
        Kicked {
            host: true,
            ..Kicked::default()
        }
    } else {
        Kicked {
            drop: alloc::vec![seat],
            ..Kicked::default()
        }
    }
}

/// The seats a kick command drops; `seats[i]` is `None` when nobody sits
/// there.
pub fn kick(what: Kick<'_>, seats: &[Option<Seat<'_>>]) -> Kicked {
    let everyone = |l| l != Link::Host;
    let bots = |l| l == Link::Bot;
    match what {
        Kick::Everyone => Kicked {
            drop: sweep(seats, everyone),
            ..Kicked::default()
        },
        Kick::Bots => Kicked {
            drop: sweep(seats, bots),
            ..Kicked::default()
        },
        Kick::Seat(seat) => match seats.get(seat).copied().flatten() {
            Some(_) => one(seat, seats),
            None => Kicked {
                unknown: true,
                ..Kicked::default()
            },
        },
        Kick::Handle(handle) => {
            let names: Vec<Option<&[u8]>> = seats.iter().map(|s| s.map(|(n, _)| n)).collect();
            match by_handle(handle, &names) {
                Some(seat) => one(seat, seats),
                None => {
                    let drop = if handle.eq_ignore_ascii_case(b"all") {
                        sweep(seats, everyone)
                    } else if handle.eq_ignore_ascii_case(b"allbots") {
                        sweep(seats, bots)
                    } else {
                        Vec::new()
                    };
                    Kicked {
                        drop,
                        unknown: true,
                        host: false,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> [Option<Seat<'static>>; 5] {
        [
            Some((b"Host", Link::Host)),
            Some((b"Sarge", Link::Bot)),
            None,
            Some((b"Ann", Link::Other)),
            Some((b"all", Link::Other)),
        ]
    }

    #[test]
    fn sweeps() {
        assert_eq!(kick(Kick::Everyone, &room()).drop, [1, 3, 4]);
        assert_eq!(kick(Kick::Bots, &room()).drop, [1]);
    }

    #[test]
    fn numbers() {
        let r = room();
        assert_eq!(kick(Kick::Seat(3), &r).drop, [3]);
        assert_eq!(kick(Kick::Seat(1), &r).drop, [1]);
        assert!(kick(Kick::Seat(0), &r).host);
        assert!(kick(Kick::Seat(0), &r).drop.is_empty());
        assert!(kick(Kick::Seat(2), &r).unknown);
        assert!(kick(Kick::Seat(9), &r).unknown);
    }

    #[test]
    fn handles() {
        let r = room();
        assert_eq!(kick(Kick::Handle(b"ann"), &r).drop, [3]);
        assert_eq!(
            kick(Kick::Handle(b"0"), &r),
            Kicked {
                host: true,
                ..Kicked::default()
            }
        );
        assert_eq!(kick(Kick::Handle(b"all"), &r).drop, [4]);
        assert!(!kick(Kick::Handle(b"all"), &r).unknown);
        let none = [
            Some((b"A".as_slice(), Link::Other)),
            Some((b"b", Link::Bot)),
        ];
        let k = kick(Kick::Handle(b"ALLBOTS"), &none);
        assert_eq!((k.drop, k.unknown), (alloc::vec![1], true));
        let k = kick(Kick::Handle(b"All"), &none);
        assert_eq!((k.drop, k.unknown), (alloc::vec![0, 1], true));
        assert_eq!(
            kick(Kick::Handle(b"nobody"), &none),
            Kicked {
                unknown: true,
                ..Kicked::default()
            }
        );
    }
}
