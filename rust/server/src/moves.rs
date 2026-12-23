//! What the server makes of the moves a client packet carries: whether the
//! count is believable, whether the client may be moved at all yet, and
//! which of the moves run.
//!
//! The rules, as the stock server keeps them (`SV_UserMove` in
//! `sv_client.c` is the reference):
//!
//! - a packet carries 1 to 32 moves; any other count is ignored unread;
//! - on a pure server a client that has not yet proved its pak list
//!   (sent no `cp` command) is moved by nobody: if it is already in the
//!   game it is sent the gamestate again, otherwise the moves are
//!   ignored. One that did send `cp` but failed it is dropped (after the
//!   first move has brought a primed client into the game);
//! - the first move a primed client sends brings it into the game, and that
//!   move counts as the last one it ran;
//! - a client not in the game runs nothing and has no delta base;
//! - a move newer than the packet's last one (it predates a
//!   `map_restart`), or not newer than the last one run, is skipped;
//!   every other runs, oldest first, each becoming the last one run.

/// The most moves in one packet (`MAX_PACKET_USERCMDS`).
pub const MOST_MOVES: usize = 32;

/// Whether a packet's move count is worth reading the moves for.
pub fn count_is_believable(count: i32) -> bool {
    (1..=MOST_MOVES as i32).contains(&count)
}

/// What the server knows of the client's standing to be moved.
#[derive(Clone, Copy, Debug)]
pub struct Standing {
    /// `sv_pure` is on.
    pub pure_server: bool,
    /// The client's pak list was accepted (`pureAuthentic`).
    pub authentic: bool,
    /// The client has sent its `cp` command.
    pub sent_checksums: bool,
    /// The client is in the game.
    pub active: bool,
    /// The client is on its way in, owed only its first move.
    pub primed: bool,
}

/// What to do with a packet's moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// Send the gamestate again and run nothing.
    Resend,
    /// Run nothing.
    Ignore,
    /// Drop the client ("Cannot validate pure client!"). `enter` when the
    /// client is first brought into the game.
    Drop { enter: bool },
    /// The client is not in the game: run nothing and clear its delta base.
    Idle,
    /// Run the moves that are due. `enter` when the client is first brought
    /// into the game by the first of them.
    Run { enter: bool },
}

impl Standing {
    /// What the packet's moves may do.
    pub fn gate(&self) -> Gate {
        if self.pure_server && !self.authentic && !self.sent_checksums {
            return if self.active {
                Gate::Resend
            } else {
                Gate::Ignore
            };
        }
        let enter = self.primed;
        if self.pure_server && !self.authentic {
            return Gate::Drop { enter };
        }
        if !self.active && !enter {
            return Gate::Idle;
        }
        Gate::Run { enter }
    }
}

/// Which of a packet's moves run, as a bit set (bit `i` for move `i`).
///
/// `times` are the server times the moves carry, oldest first; `last_run`
/// is the time of the last move the client ran; `entering` when the first
/// move has just brought the client into the game and so counts as run.
pub fn due(times: &[i32], last_run: i32, entering: bool) -> u32 {
    let Some(&newest) = times.last() else {
        return 0;
    };
    let mut last = match (entering, times.first()) {
        (true, Some(&first)) => first,
        _ => last_run,
    };
    let mut set = 0;
    for (i, &time) in times.iter().enumerate().take(MOST_MOVES) {
        if time > newest || time <= last {
            continue;
        }
        set |= 1 << i;
        last = time;
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standing() -> Standing {
        Standing {
            pure_server: false,
            authentic: false,
            sent_checksums: false,
            active: true,
            primed: false,
        }
    }

    #[test]
    fn counts_run_from_one_to_thirty_two() {
        assert!(!count_is_believable(0));
        assert!(!count_is_believable(-1));
        assert!(count_is_believable(1));
        assert!(count_is_believable(32));
        assert!(!count_is_believable(33));
    }

    #[test]
    fn an_impure_server_moves_whoever_is_in() {
        assert_eq!(standing().gate(), Gate::Run { enter: false });
        let primed = Standing {
            active: false,
            primed: true,
            ..standing()
        };
        assert_eq!(primed.gate(), Gate::Run { enter: true });
        let waiting = Standing {
            active: false,
            ..standing()
        };
        assert_eq!(waiting.gate(), Gate::Idle);
    }

    #[test]
    fn a_pure_client_without_checksums_is_resent_or_ignored() {
        let pure = Standing {
            pure_server: true,
            ..standing()
        };
        assert_eq!(pure.gate(), Gate::Resend);
        let primed = Standing {
            active: false,
            primed: true,
            ..pure
        };
        assert_eq!(primed.gate(), Gate::Ignore);
    }

    #[test]
    fn a_pure_client_that_failed_is_dropped_after_entering() {
        let failed = Standing {
            pure_server: true,
            sent_checksums: true,
            ..standing()
        };
        assert_eq!(failed.gate(), Gate::Drop { enter: false });
        let primed = Standing {
            active: false,
            primed: true,
            ..failed
        };
        assert_eq!(primed.gate(), Gate::Drop { enter: true });
        let good = Standing {
            authentic: true,
            ..failed
        };
        assert_eq!(good.gate(), Gate::Run { enter: false });
    }

    #[test]
    fn moves_run_oldest_first_and_only_once() {
        assert_eq!(due(&[100, 150, 200], 100, false), 0b110);
        assert_eq!(due(&[100, 150, 200], 0, false), 0b111);
        assert_eq!(due(&[100, 150, 200], 200, false), 0);
    }

    #[test]
    fn moves_newer_than_the_last_belong_to_before_a_restart() {
        assert_eq!(due(&[500, 150, 200], 0, false), 0b110);
        assert_eq!(due(&[100, 90, 120], 0, false), 0b101);
    }

    #[test]
    fn a_move_that_does_not_advance_the_clock_is_skipped() {
        assert_eq!(due(&[100, 100, 100], 0, false), 0b001);
    }

    #[test]
    fn entering_counts_the_first_move_as_run() {
        assert_eq!(due(&[100, 150, 200], 0, true), 0b110);
        assert_eq!(due(&[100], 0, true), 0);
        assert_eq!(due(&[], 0, false), 0);
    }
}
