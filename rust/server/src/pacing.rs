//! Snapshot pacing: when a client is due its next snapshot, and how long its
//! line needs to drain before another message may go out.
//!
//! The rules, as the stock server keeps them (`SV_SendClientMessages` in
//! `sv_snapshot.c` and `SV_RateMsec` in `sv_main.c` are the reference):
//!
//! - a client is due when the time since its last snapshot reaches its
//!   snapshot interval, stretched by the game's time scale;
//! - a client that is downloading gets no snapshots, and one whose packet
//!   queue still holds fragments is skipped and marked as rate-delayed (a
//!   snapshot sent now would break delta compression);
//! - loopback and (when forced) LAN clients are never metered; the others
//!   wait until their last message has passed through their rate, counted
//!   with the UDP/IP header of their address family, scaled by time scale;
//! - the rate is clamped by the server's maximum, then raised by its minimum,
//!   and neither limit ever goes below 1000.

/// Bytes of UDP and IPv4 header counted on top of every message.
pub const UDP_IP4_HEADER: i32 = 28;
/// Bytes of UDP and IPv6 header counted on top of every message.
pub const UDP_IP6_HEADER: i32 = 48;

/// What the server's rate limits and the client's own setting make of one
/// client's line.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    /// The client's `rate` setting, bytes per second.
    pub rate: i32,
    /// `sv_maxRate`; 0 is no limit.
    pub max_rate: i32,
    /// `sv_minRate`; 0 is no limit.
    pub min_rate: i32,
    /// The game's time scale.
    pub timescale: f32,
    /// Whether the client's address is IPv6.
    pub ipv6: bool,
}

impl Line {
    /// The rate the server meters this client by.
    pub fn effective_rate(&self) -> i32 {
        let mut rate = self.rate;
        if self.max_rate != 0 {
            rate = rate.min(self.max_rate.max(1000));
        }
        if self.min_rate != 0 {
            rate = rate.max(self.min_rate.max(1000));
        }
        rate
    }

    /// Milliseconds until another message may go, given the size of the last
    /// one and the time since it was sent. Zero when the line is clear.
    pub fn wait(&self, last_size: i32, since_sent: i32) -> i32 {
        let header = if self.ipv6 {
            UDP_IP6_HEADER
        } else {
            UDP_IP4_HEADER
        };
        let size = last_size.wrapping_add(header);
        // The stock server divides by zero (a trap) when the scaled rate
        // truncates to nothing; a one-byte-per-second line is the nearest
        // thing that does not stop the server.
        let scaled = ((self.effective_rate() as f32 * self.timescale) as i32).max(1);
        let needed = size.wrapping_mul(1000).wrapping_div(scaled);
        if since_sent > needed {
            0
        } else {
            needed - since_sent
        }
    }
}

/// What the send loop knows about one client before metering its line.
#[derive(Clone, Copy, Debug)]
pub struct Client {
    /// Milliseconds since its last snapshot.
    pub since_snapshot: i32,
    /// Its snapshot interval, milliseconds.
    pub interval: i32,
    /// The game's time scale.
    pub timescale: f32,
    /// A download is in progress.
    pub downloading: bool,
    /// The packet queue still holds unsent fragments.
    pub backlog: bool,
    /// Loopback, or LAN with forced rates: never metered.
    pub unmetered: bool,
}

/// What to do with a connected client this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Leave it alone.
    Skip,
    /// Skip it and note that the rate held a snapshot back.
    Delayed,
    /// Send the snapshot.
    Send,
    /// Due, but its line must be asked ([`Line::wait`]) first.
    Meter,
}

impl Client {
    /// Decide this client's turn.
    pub fn turn(&self) -> Turn {
        let not_due = (self.since_snapshot as f32) < self.interval as f32 * self.timescale;
        if not_due || self.downloading {
            Turn::Skip
        } else if self.backlog {
            Turn::Delayed
        } else if self.unmetered {
            Turn::Send
        } else {
            Turn::Meter
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> Line {
        Line {
            rate: 25000,
            max_rate: 0,
            min_rate: 0,
            timescale: 1.0,
            ipv6: false,
        }
    }

    #[test]
    fn wait_counts_header_and_elapsed() {
        // (1000 + 28) * 1000 / 25000 = 41
        assert_eq!(line().wait(1000, 0), 41);
        assert_eq!(line().wait(1000, 40), 1);
        assert_eq!(line().wait(1000, 41), 0);
        assert_eq!(line().wait(1000, 500), 0);
    }

    #[test]
    fn ipv6_header_is_bigger() {
        let l = Line {
            ipv6: true,
            ..line()
        };
        assert_eq!(l.wait(1000, 0), 1048 * 1000 / 25000);
    }

    #[test]
    fn limits_clamp_and_never_go_below_1000() {
        let l = Line {
            max_rate: 500,
            ..line()
        };
        assert_eq!(l.effective_rate(), 1000);
        let l = Line {
            max_rate: 8000,
            ..line()
        };
        assert_eq!(l.effective_rate(), 8000);
        let l = Line {
            min_rate: 30000,
            ..line()
        };
        assert_eq!(l.effective_rate(), 30000);
        // minimum is applied after maximum and wins
        let l = Line {
            max_rate: 8000,
            min_rate: 10000,
            ..line()
        };
        assert_eq!(l.effective_rate(), 10000);
        let l = Line {
            rate: 2000,
            min_rate: 10,
            ..line()
        };
        assert_eq!(l.effective_rate(), 2000);
    }

    #[test]
    fn timescale_scales_rate_by_truncation() {
        let l = Line {
            timescale: 0.5,
            ..line()
        };
        assert_eq!(l.wait(1000, 0), 1028 * 1000 / 12500);
        let l = Line {
            timescale: 0.00001,
            ..line()
        };
        assert_eq!(l.wait(10, 0), 38 * 1000);
    }

    fn client() -> Client {
        Client {
            since_snapshot: 50,
            interval: 50,
            timescale: 1.0,
            downloading: false,
            backlog: false,
            unmetered: false,
        }
    }

    #[test]
    fn turn_order() {
        assert_eq!(client().turn(), Turn::Meter);
        assert_eq!(
            Client {
                since_snapshot: 49,
                ..client()
            }
            .turn(),
            Turn::Skip
        );
        assert_eq!(
            Client {
                timescale: 2.0,
                ..client()
            }
            .turn(),
            Turn::Skip
        );
        // not due beats everything; download beats backlog
        assert_eq!(
            Client {
                since_snapshot: 0,
                backlog: true,
                ..client()
            }
            .turn(),
            Turn::Skip
        );
        assert_eq!(
            Client {
                downloading: true,
                backlog: true,
                ..client()
            }
            .turn(),
            Turn::Skip
        );
        assert_eq!(
            Client {
                backlog: true,
                ..client()
            }
            .turn(),
            Turn::Delayed
        );
        assert_eq!(
            Client {
                backlog: true,
                unmetered: true,
                ..client()
            }
            .turn(),
            Turn::Delayed
        );
        assert_eq!(
            Client {
                unmetered: true,
                ..client()
            }
            .turn(),
            Turn::Send
        );
    }
}
