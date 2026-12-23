//! How many connectionless requests (status, info, rcon, challenge) an
//! address may make before the server stops answering: a leaky bucket that
//! drains one request per period and holds at most a burst.
//!
//! The rules, as the stock server keeps them (`SVC_RateLimit` in
//! `sv_main.c` is the reference):
//!
//! - every whole period since the bucket was last looked at drains one
//!   request; the remainder of the period is kept, not lost;
//! - a clock that ran backwards, or an idle spell of more than a bucket's
//!   worth of periods, empties the bucket and starts it afresh;
//! - a request is refused when the bucket already holds the burst, and does
//!   not count against it then;
//! - the held count lives in a signed byte, as the stock bucket's does.
//!
//! Which bucket an address is held to is the [`FloodBook`]'s
//! (`SVC_BucketForAddress` is the reference):
//!
//! - an address finds the bucket it was given, however long ago, unless a
//!   newcomer's scan gave it away first;
//! - a newcomer takes the first free place in book order, and every
//!   expired bucket the scan meets before it (idle more than burst times
//!   period by the newcomer's numbers, or with a clock that ran backwards)
//!   is given away on the way; a bucket last drained at time 0 or before
//!   never expires;
//! - with all 16384 places held the request is refused;
//! - loopback, bot and broadcast askers are never found again, so each of
//!   their requests takes a place of its own.

use alloc::vec;
use alloc::vec::Vec;

/// What one address has asked for lately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bucket {
    /// Time the bucket was last drained to.
    pub last_time: i32,
    /// Requests held.
    pub held: i8,
}

impl Bucket {
    /// A request at `now`, with room for `burst` requests draining one per
    /// `period` milliseconds. True when it is refused.
    pub fn refuses(&mut self, now: i32, burst: i32, period: i32) -> bool {
        let interval = now.wrapping_sub(self.last_time);
        // A zero period would trap the stock server; treat it as one.
        let period = period.max(1);
        let expired = interval / period;
        let remainder = interval % period;
        if expired > i32::from(self.held) || interval < 0 {
            self.held = 0;
            self.last_time = now;
        } else {
            // expired <= held, so it fits the byte.
            self.held = self.held.wrapping_sub(expired as i8);
            self.last_time = now.wrapping_sub(remainder);
        }
        if i32::from(self.held) < burst {
            self.held = self.held.wrapping_add(1);
            false
        } else {
            true
        }
    }
}

/// Buckets the book holds at most; an address finding none is refused.
pub const FLOOD_BUCKETS: usize = 16384;
/// Hash chains addresses are filed under.
const CHAINS: usize = 1024;

/// Who is asking, as the network layer names them. Both byte fields are
/// carried whatever the family: the stock book matches an IPv4 bucket
/// against the asker's IPv4 bytes even when the asker is IPv6 (and the
/// other way round), and that is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asker {
    pub family: AskerFamily,
    pub v4: [u8; 4],
    pub v6: [u8; 16],
}

/// The address family of an asker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AskerFamily {
    /// No address (a failed lookup): never filed, never refused.
    #[default]
    Unknown,
    V4,
    V6,
    /// Loopback, bots, broadcast: filed, but no later request finds the
    /// bucket again, so each request takes a fresh one.
    Unnamed,
}

impl Asker {
    /// The chain the asker is filed under: a weighted byte sum folded to
    /// ten bits; unnamed askers all land in chain 0.
    fn chain(&self) -> usize {
        let bytes: &[u8] = match self.family {
            AskerFamily::V4 => &self.v4,
            AskerFamily::V6 => &self.v6,
            _ => &[],
        };
        let sum: u32 = bytes
            .iter()
            .zip(119u32..)
            .map(|(&b, w)| u32::from(b) * w)
            .sum();
        ((sum ^ (sum >> 10) ^ (sum >> 20)) as usize) & (CHAINS - 1)
    }
}

/// A bucket in the book and whose it is.
#[derive(Clone, Copy, Debug)]
struct Filed {
    owner: Asker,
    chain: u16,
    bucket: Bucket,
}

impl Filed {
    /// Whether a later asker is taken for this bucket's owner.
    fn answers(&self, asker: &Asker) -> bool {
        match self.owner.family {
            AskerFamily::V4 => self.owner.v4 == asker.v4,
            AskerFamily::V6 => self.owner.v6 == asker.v6,
            _ => false,
        }
    }

    /// Idle long enough (or with a clock that ran backwards) to be given away.
    fn expired(&self, now: i32, burst: i32, period: i32) -> bool {
        let idle = now.wrapping_sub(self.bucket.last_time);
        self.bucket.last_time > 0 && (idle > burst.wrapping_mul(period) || idle < 0)
    }
}

/// Every address's bucket: who may ask a connectionless question now.
///
/// Placement is by first free place in book order, giving away expired
/// buckets met on the way there; an address keeps its bucket, however old,
/// until the scan for a newcomer passes over it. Places grow on demand up
/// to [`FLOOD_BUCKETS`].
#[derive(Clone, Debug)]
pub struct FloodBook {
    places: Vec<Option<Filed>>,
    /// Places filed under each chain, newest last.
    chains: Vec<Vec<u16>>,
}

impl Default for FloodBook {
    fn default() -> Self {
        Self::new()
    }
}

impl FloodBook {
    pub fn new() -> Self {
        Self {
            places: Vec::new(),
            chains: vec![Vec::new(); CHAINS],
        }
    }

    /// A request from `asker`: its bucket is looked up (or a place found) at
    /// `found_at`, then charged at `now`. True when it is refused.
    pub fn refuses(
        &mut self,
        asker: &Asker,
        found_at: i32,
        now: i32,
        burst: i32,
        period: i32,
    ) -> bool {
        if asker.family == AskerFamily::Unknown {
            return Bucket {
                last_time: found_at,
                held: 0,
            }
            .refuses(now, burst, period);
        }
        match self.place_of(asker, found_at, burst, period) {
            Some(place) => {
                let filed = self.places[place].as_mut().expect("placed");
                filed.bucket.refuses(now, burst, period)
            }
            None => true,
        }
    }

    fn place_of(&mut self, asker: &Asker, now: i32, burst: i32, period: i32) -> Option<usize> {
        let chain = asker.chain();
        if let Some(&place) = self.chains[chain]
            .iter()
            .rev()
            .find(|&&p| self.places[usize::from(p)].is_some_and(|f| f.answers(asker)))
        {
            return Some(usize::from(place));
        }
        let mut free = None;
        for place in 0..self.places.len() {
            if let Some(filed) = self.places[place] {
                if !filed.expired(now, burst, period) {
                    continue;
                }
                self.chains[usize::from(filed.chain)].retain(|&p| usize::from(p) != place);
                self.places[place] = None;
            }
            free = Some(place);
            break;
        }
        let place = match free {
            Some(place) => place,
            None if self.places.len() < FLOOD_BUCKETS => {
                self.places.push(None);
                self.places.len() - 1
            }
            None => return None,
        };
        self.places[place] = Some(Filed {
            owner: *asker,
            chain: chain as u16,
            bucket: Bucket {
                last_time: now,
                held: 0,
            },
        });
        self.chains[chain].push(place as u16);
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(a: [u8; 4]) -> Asker {
        Asker {
            family: AskerFamily::V4,
            v4: a,
            v6: [0; 16],
        }
    }

    #[test]
    fn an_address_keeps_its_bucket() {
        let mut book = FloodBook::new();
        let a = v4([10, 0, 0, 1]);
        for _ in 0..10 {
            assert!(!book.refuses(&a, 100, 100, 10, 1000));
        }
        assert!(book.refuses(&a, 100, 100, 10, 1000));
        assert!(!book.refuses(&v4([10, 0, 0, 2]), 100, 100, 10, 1000));
    }

    #[test]
    fn unnamed_askers_take_a_fresh_bucket_each_time() {
        let mut book = FloodBook::new();
        let lo = Asker {
            family: AskerFamily::Unnamed,
            ..Asker::default()
        };
        for _ in 0..20 {
            assert!(!book.refuses(&lo, 100, 100, 10, 1000));
        }
        assert_eq!(book.places.len(), 20);
    }

    #[test]
    fn a_full_book_refuses_until_a_bucket_expires() {
        let mut book = FloodBook::new();
        for i in 0..FLOOD_BUCKETS as u32 {
            assert!(!book.refuses(&v4(i.to_be_bytes()), 100, 100, 10, 1000));
        }
        let late = v4([200, 0, 0, 1]);
        assert!(book.refuses(&late, 100, 100, 10, 1000));
        // Idle past burst * period: the first place is given away.
        assert!(!book.refuses(&late, 10101, 10101, 10, 1000));
        assert!(book.places[0].is_some_and(|f| f.owner == late));
    }

    #[test]
    fn a_bucket_started_at_time_zero_is_never_given_away() {
        let mut book = FloodBook::new();
        book.refuses(&v4([1, 1, 1, 1]), 0, 0, 10, 1000);
        book.refuses(&v4([2, 2, 2, 2]), 50000, 50000, 10, 1000);
        assert_eq!(book.places.len(), 2);
    }

    #[test]
    fn a_burst_is_let_through_then_refused() {
        let mut b = Bucket::default();
        for _ in 0..10 {
            assert!(!b.refuses(0, 10, 1000));
        }
        assert!(b.refuses(0, 10, 1000));
        assert!(b.refuses(0, 10, 1000));
    }

    #[test]
    fn each_period_drains_one_and_keeps_the_remainder() {
        let mut b = Bucket::default();
        for _ in 0..10 {
            b.refuses(0, 10, 1000);
        }
        assert!(b.refuses(999, 10, 1000));
        assert!(!b.refuses(1999, 10, 1000));
        assert_eq!(b.last_time, 1000);
        assert_eq!(b.held, 10);
        assert!(b.refuses(1999, 10, 1000));
    }

    #[test]
    fn a_long_idle_or_a_backwards_clock_starts_afresh() {
        let mut b = Bucket {
            last_time: 0,
            held: 3,
        };
        assert!(!b.refuses(4000, 10, 1000));
        assert_eq!((b.last_time, b.held), (4000, 1));
        let mut b = Bucket {
            last_time: 500,
            held: 9,
        };
        assert!(!b.refuses(100, 10, 1000));
        assert_eq!((b.last_time, b.held), (100, 1));
    }

    #[test]
    fn exactly_the_held_count_of_periods_empties_without_reset() {
        let mut b = Bucket {
            last_time: 0,
            held: 3,
        };
        assert!(!b.refuses(3500, 10, 1000));
        assert_eq!((b.last_time, b.held), (3000, 1));
    }

    #[test]
    fn the_count_wraps_in_a_byte_like_the_stock_bucket() {
        let mut b = Bucket {
            last_time: 0,
            held: 127,
        };
        assert!(!b.refuses(0, 200, 1000));
        assert_eq!(b.held, -128);
    }

    #[test]
    fn a_refused_request_is_not_counted() {
        let mut b = Bucket {
            last_time: 0,
            held: 2,
        };
        assert!(b.refuses(0, 2, 100));
        assert_eq!(b.held, 2);
    }
}
