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

#[cfg(test)]
mod tests {
    use super::*;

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
