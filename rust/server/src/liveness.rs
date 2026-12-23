//! Whether a client is still there: the ping the game is shown for it, and
//! how long silence is borne before its seat is taken back.
//!
//! The rules, as the stock server keeps them (`SV_CalcPings` and
//! `SV_CheckTimeouts` in `sv_main.c` are the reference):
//!
//! - a seat that is not in the game, or has no entity yet, shows 999; a bot
//!   shows 0;
//! - a person shows the mean round trip of the snapshots they have
//!   acknowledged (a message number of 0 or less is not an acknowledgement),
//!   999 when none, and never more than 999;
//! - a packet time from the future (a map change restarts the clock) is
//!   pulled back to now;
//! - a zombie silent past the zombie time is freed;
//! - a connected client silent past the timeout is dropped on its sixth
//!   consecutive silent frame, not before (a debugger pause must not drop
//!   anyone); any other frame forgets the count.

/// What the game is shown for a seat nobody is playing in.
pub const NO_PING: i32 = 999;

/// What the server knows of a seat when it works out the ping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupant {
    /// Not fully in the game, or not yet given an entity.
    Away,
    /// A bot.
    Bot,
    /// A person.
    Person,
}

/// One snapshot's message numbers: when it was sent and when the client
/// acknowledged it (0 or less: not yet).
#[derive(Clone, Copy, Debug)]
pub struct Round {
    /// Time the snapshot message went out.
    pub sent: i32,
    /// Time the client acknowledged it.
    pub acked: i32,
}

/// The ping to show for a seat.
pub fn ping(who: Occupant, rounds: &[Round]) -> i32 {
    match who {
        Occupant::Away => NO_PING,
        Occupant::Bot => 0,
        Occupant::Person => {
            let (total, count) = rounds
                .iter()
                .filter(|r| r.acked > 0)
                .fold((0i32, 0i32), |(t, c), r| {
                    (t.wrapping_add(r.acked.wrapping_sub(r.sent)), c + 1)
                });
            if count == 0 {
                NO_PING
            } else {
                (total / count).min(NO_PING)
            }
        }
    }
}

/// How a seat stands for the timeout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    /// Free: nothing to judge.
    Free,
    /// Disconnected, kept a while so the last reliable messages can resend.
    Zombie,
    /// Connected, primed or active.
    Joined,
}

/// What to do with a seat this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Leave it.
    Keep,
    /// A zombie whose time is up: the seat can be reused.
    Free,
    /// Drop the client for timing out, and free the seat at once.
    Drop,
}

/// Silent frames borne beyond which a client is dropped.
pub const PATIENCE: i32 = 5;

/// A seat's silence.
#[derive(Clone, Copy, Debug)]
pub struct Silence {
    /// Time the last packet arrived.
    pub last_heard: i32,
    /// Consecutive frames past the timeout.
    pub strikes: i32,
}

impl Silence {
    /// Judge this frame at server time `now`; limits are in seconds.
    pub fn judge(&mut self, seat: Seat, now: i32, timeout: i32, zombie: i32) -> Verdict {
        let drop_point = now.wrapping_sub(timeout.wrapping_mul(1000));
        let zombie_point = now.wrapping_sub(zombie.wrapping_mul(1000));
        if self.last_heard > now {
            self.last_heard = now;
        }
        if seat == Seat::Zombie && self.last_heard < zombie_point {
            return Verdict::Free;
        }
        if seat != Seat::Free && seat != Seat::Zombie && self.last_heard < drop_point {
            self.strikes += 1;
            if self.strikes > PATIENCE {
                return Verdict::Drop;
            }
        } else {
            self.strikes = 0;
        }
        Verdict::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(sent: i32, acked: i32) -> Round {
        Round { sent, acked }
    }

    #[test]
    fn absent_and_bots_show_fixed_pings() {
        assert_eq!(ping(Occupant::Away, &[r(0, 50)]), 999);
        assert_eq!(ping(Occupant::Bot, &[r(0, 50)]), 0);
    }

    #[test]
    fn a_person_shows_the_mean_of_acknowledged_rounds() {
        let rounds = [r(100, 150), r(200, 0), r(300, 400), r(0, -5)];
        assert_eq!(ping(Occupant::Person, &rounds), 75);
        assert_eq!(ping(Occupant::Person, &[r(5, 0)]), 999);
        assert_eq!(ping(Occupant::Person, &[]), 999);
        assert_eq!(ping(Occupant::Person, &[r(1, 5000)]), 999);
    }

    #[test]
    fn mean_truncates_toward_zero() {
        assert_eq!(ping(Occupant::Person, &[r(10, 12), r(10, 13)]), 2);
    }

    fn quiet() -> Silence {
        Silence {
            last_heard: 0,
            strikes: 0,
        }
    }

    #[test]
    fn dropped_on_the_sixth_silent_frame() {
        let mut s = quiet();
        for _ in 0..5 {
            assert_eq!(s.judge(Seat::Joined, 200_000, 200, 2), Verdict::Keep);
            assert_eq!(s.last_heard, 0);
        }
        // exactly at the point is not past it
        assert_eq!(s.strikes, 0);
        for n in 1..=5 {
            assert_eq!(s.judge(Seat::Joined, 200_001, 200, 2), Verdict::Keep);
            assert_eq!(s.strikes, n);
        }
        assert_eq!(s.judge(Seat::Joined, 200_001, 200, 2), Verdict::Drop);
    }

    #[test]
    fn a_heard_client_forgets_strikes() {
        let mut s = Silence {
            last_heard: 0,
            strikes: 4,
        };
        s.last_heard = 199_999;
        assert_eq!(s.judge(Seat::Joined, 200_001, 200, 2), Verdict::Keep);
        assert_eq!(s.strikes, 0);
    }

    #[test]
    fn zombies_are_freed_once_their_time_is_up() {
        let mut s = Silence {
            last_heard: 1000,
            strikes: 0,
        };
        assert_eq!(s.judge(Seat::Zombie, 3000, 200, 2), Verdict::Keep);
        assert_eq!(s.judge(Seat::Zombie, 3001, 200, 2), Verdict::Free);
    }

    #[test]
    fn zombies_and_free_seats_are_never_dropped() {
        let mut s = Silence {
            last_heard: 0,
            strikes: 9,
        };
        assert_eq!(s.judge(Seat::Free, 900_000, 200, 2), Verdict::Keep);
        assert_eq!(s.strikes, 0);
        assert_eq!(s.judge(Seat::Zombie, 1000, 200, 2), Verdict::Keep);
    }

    #[test]
    fn a_future_packet_time_is_pulled_back() {
        let mut s = Silence {
            last_heard: 9000,
            strikes: 0,
        };
        s.judge(Seat::Joined, 5000, 200, 2);
        assert_eq!(s.last_heard, 5000);
    }
}
