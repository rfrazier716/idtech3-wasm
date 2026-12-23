//! What the server makes of a packet from a connected client before it
//! reads the moves: whether the packet's acknowledgements are believable,
//! whether it belongs to the gamestate now in play, and which of the
//! reliable commands it carries are run.
//!
//! The rules, as the stock server keeps them (the header checks in
//! `SV_ExecuteClientMessage` and `SV_ClientCommand` in `sv_client.c` are the
//! reference):
//!
//! - a negative message acknowledgement is illegible: the packet is
//!   dropped and the client's reliable acknowledgement is not touched;
//! - a reliable acknowledgement ahead of what was sent, or a whole window
//!   (64 commands) or more behind it, is illegible: the client is taken to
//!   have acknowledged everything and the packet is dropped;
//! - a packet for another gamestate is dropped, unless the client is
//!   downloading (it has a download in progress, or its last command
//!   asked for the next block): one sent between the last `map_restart` and
//!   now is simply late; any other one means the client lost the
//!   gamestate it was sent if it is not yet in the game and has
//!   acknowledged a message past it, and the gamestate goes again;
//! - the first current packet after a gamestate went out tells the server
//!   the client has it, so real server time can resume;
//! - a reliable command whose number was already run is skipped; one that
//!   skips numbers drops the client (the stock count printed is the gap
//!   plus two, kept); otherwise it runs;
//! - flood protection: an active client of a dedicated server that sends a
//!   command less than a second after its previous one has it run
//!   unheeded (only the engine's own commands are honoured); every
//!   command, heeded or not, restarts the second.

/// How many reliable commands may be in flight to a client
/// (`MAX_RELIABLE_COMMANDS`).
pub const RELIABLE_WINDOW: i32 = 64;

/// How long after one reliable command the next is heeded, in ms.
pub const COMMAND_SPACING: i32 = 1000;

/// The numbers a client packet starts with, and what the server knows of
/// the client and its own gamestate to judge them.
#[derive(Clone, Copy, Debug)]
pub struct Packet<'a> {
    /// The gamestate generation the client says it is in.
    pub server_id: i32,
    /// The last server message the client received.
    pub message_ack: i32,
    /// The last reliable server command the client received.
    pub reliable_ack: i32,
    /// The last reliable server command queued for the client.
    pub reliable_sent: i32,
    /// Whether the client has a download in progress.
    pub downloading: bool,
    /// The last reliable command the client sent.
    pub last_command: &'a [u8],
    /// Whether the client is in the game.
    pub active: bool,
    /// The message the client's gamestate went out in.
    pub gamestate_message: i32,
    /// Whether the client is still owed the news that its gamestate
    /// arrived (the server is sending it frozen time until then).
    pub awaiting_gamestate_ack: bool,
}

/// The gamestate generations in play.
#[derive(Clone, Copy, Debug)]
pub struct Generation {
    /// The current one.
    pub current: i32,
    /// The one the last `map_restart` started from.
    pub restarted: i32,
}

/// What to do with a client packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The message acknowledgement is negative: drop the packet.
    BadMessageAck,
    /// The reliable acknowledgement is out of the window: take everything
    /// as acknowledged and drop the packet.
    BadReliableAck,
    /// Sent before the client caught the last `map_restart`: drop it.
    Late,
    /// The client lost its gamestate: send it again, drop the packet.
    Resend,
    /// From another gamestate, nothing to do but drop it.
    Stale,
    /// Current: read on. `gamestate_acked` when the server may stop
    /// sending frozen time.
    Current { gamestate_acked: bool },
}

impl Packet<'_> {
    /// Judge the packet's header.
    pub fn judge(&self, generation: Generation) -> Verdict {
        if self.message_ack < 0 {
            return Verdict::BadMessageAck;
        }
        let in_flight = self.reliable_sent.wrapping_sub(self.reliable_ack);
        if !(0..RELIABLE_WINDOW).contains(&in_flight) {
            return Verdict::BadReliableAck;
        }
        let other = self.server_id != generation.current;
        if other && !self.downloading && !asks_next_block(self.last_command) {
            return if (generation.restarted..generation.current).contains(&self.server_id) {
                Verdict::Late
            } else if !self.active && self.message_ack > self.gamestate_message {
                Verdict::Resend
            } else {
                Verdict::Stale
            };
        }
        Verdict::Current {
            gamestate_acked: self.awaiting_gamestate_ack && !other,
        }
    }
}

fn asks_next_block(command: &[u8]) -> bool {
    command.windows(6).any(|w| w == b"nextdl")
}

/// What the server holds of a client's reliable commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Commands {
    /// The number of the last one run.
    pub last_run: i32,
    /// The time before which another one goes unheeded.
    pub quiet_until: i32,
}

/// When flood protection applies to a client.
#[derive(Clone, Copy, Debug)]
pub struct Guard {
    /// The server runs alongside a local client (a listen server, as in a
    /// browser): no flood protection.
    pub listen: bool,
    /// The client is in the game (downloads may send many commands).
    pub active: bool,
    /// `sv_floodProtect`.
    pub enabled: bool,
}

/// What to do with one reliable command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// Already run: skip it, read on.
    Seen,
    /// Numbers were skipped: drop the client. `reported` is the count the
    /// stock server prints (the gap plus two).
    Lost { reported: i32 },
    /// Run it; `heeded` false when flood protection has the game ignore it.
    /// Once run, call [`Commands::ran`].
    Run { heeded: bool },
}

impl Commands {
    /// Judge reliable command `number` arriving at `now`.
    pub fn arrive(&mut self, number: i32, now: i32, guard: Guard) -> Arrival {
        if self.last_run >= number {
            return Arrival::Seen;
        }
        if number > self.last_run.wrapping_add(1) {
            return Arrival::Lost {
                reported: number.wrapping_sub(self.last_run).wrapping_add(1),
            };
        }
        let flooding = !guard.listen && guard.active && guard.enabled && now < self.quiet_until;
        self.quiet_until = now.wrapping_add(COMMAND_SPACING);
        Arrival::Run { heeded: !flooding }
    }

    /// Note that command `number` has run. Kept apart from
    /// [`Commands::arrive`] because a command's handler (a gamestate sent
    /// in answer) still sees the previous number.
    pub fn ran(&mut self, number: i32) {
        self.last_run = number;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Generation = Generation {
        current: 30,
        restarted: 20,
    };

    fn packet() -> Packet<'static> {
        Packet {
            server_id: 30,
            message_ack: 100,
            reliable_ack: 10,
            reliable_sent: 12,
            downloading: false,
            last_command: b"say hi",
            active: true,
            gamestate_message: 90,
            awaiting_gamestate_ack: false,
        }
    }

    #[test]
    fn a_current_packet_reads_on() {
        assert_eq!(
            packet().judge(NOW),
            Verdict::Current {
                gamestate_acked: false
            }
        );
    }

    #[test]
    fn a_negative_message_ack_is_illegible_before_anything_else() {
        let p = Packet {
            message_ack: -1,
            reliable_ack: 9999,
            server_id: 1,
            ..packet()
        };
        assert_eq!(p.judge(NOW), Verdict::BadMessageAck);
        assert_eq!(
            Packet {
                message_ack: 0,
                ..packet()
            }
            .judge(NOW),
            packet().judge(NOW)
        );
    }

    #[test]
    fn the_reliable_ack_must_sit_inside_the_window() {
        let at = |ack| {
            Packet {
                reliable_ack: ack,
                reliable_sent: 100,
                ..packet()
            }
            .judge(NOW)
        };
        assert_eq!(at(101), Verdict::BadReliableAck);
        assert_eq!(at(100), packet().judge(NOW));
        assert_eq!(at(37), packet().judge(NOW));
        assert_eq!(at(36), Verdict::BadReliableAck);
    }

    #[test]
    fn a_packet_from_before_the_restart_is_late() {
        let from = |id| {
            Packet {
                server_id: id,
                ..packet()
            }
            .judge(NOW)
        };
        assert_eq!(from(20), Verdict::Late);
        assert_eq!(from(29), Verdict::Late);
        assert_eq!(from(19), Verdict::Stale);
        assert_eq!(from(31), Verdict::Stale);
    }

    #[test]
    fn a_lost_gamestate_goes_again_only_before_entering_and_once_passed() {
        let old = |active, ack| {
            Packet {
                server_id: 5,
                active,
                message_ack: ack,
                ..packet()
            }
            .judge(NOW)
        };
        assert_eq!(old(false, 91), Verdict::Resend);
        assert_eq!(old(false, 90), Verdict::Stale);
        assert_eq!(old(true, 91), Verdict::Stale);
        // Late wins over resend.
        let late = Packet {
            server_id: 25,
            active: false,
            message_ack: 91,
            ..packet()
        };
        assert_eq!(late.judge(NOW), Verdict::Late);
    }

    #[test]
    fn a_downloading_client_reads_on_in_any_generation() {
        let p = Packet {
            server_id: 5,
            downloading: true,
            ..packet()
        };
        assert_eq!(
            p.judge(NOW),
            Verdict::Current {
                gamestate_acked: false
            }
        );
        let p = Packet {
            server_id: 5,
            last_command: b"nextdl 3",
            ..packet()
        };
        assert_eq!(
            p.judge(NOW),
            Verdict::Current {
                gamestate_acked: false
            }
        );
        let p = Packet {
            server_id: 5,
            last_command: b"next dl",
            ..packet()
        };
        assert_eq!(p.judge(NOW), Verdict::Stale);
    }

    #[test]
    fn the_gamestate_is_acknowledged_only_from_the_current_generation() {
        let p = Packet {
            awaiting_gamestate_ack: true,
            ..packet()
        };
        assert_eq!(
            p.judge(NOW),
            Verdict::Current {
                gamestate_acked: true
            }
        );
        let p = Packet {
            awaiting_gamestate_ack: true,
            server_id: 5,
            downloading: true,
            ..packet()
        };
        assert_eq!(
            p.judge(NOW),
            Verdict::Current {
                gamestate_acked: false
            }
        );
    }

    const DEDICATED: Guard = Guard {
        listen: false,
        active: true,
        enabled: true,
    };

    #[test]
    fn commands_run_in_order_and_repeats_are_skipped() {
        let mut c = Commands {
            last_run: 4,
            quiet_until: 0,
        };
        assert_eq!(c.arrive(3, 0, DEDICATED), Arrival::Seen);
        assert_eq!(c.arrive(4, 0, DEDICATED), Arrival::Seen);
        assert_eq!(c.arrive(5, 0, DEDICATED), Arrival::Run { heeded: true });
        assert_eq!(c.last_run, 4, "the number moves only once the command ran");
        c.ran(5);
        assert_eq!(c.arrive(5, 0, DEDICATED), Arrival::Seen);
    }

    #[test]
    fn a_gap_drops_the_client_and_reports_the_stock_count() {
        let mut c = Commands {
            last_run: 4,
            quiet_until: 7,
        };
        assert_eq!(c.arrive(7, 0, DEDICATED), Arrival::Lost { reported: 4 });
        assert_eq!(
            c,
            Commands {
                last_run: 4,
                quiet_until: 7
            },
            "a refused command changes nothing"
        );
    }

    #[test]
    fn flood_protection_ignores_but_still_runs_and_restarts_the_second() {
        let mut c = Commands {
            last_run: 0,
            quiet_until: 0,
        };
        assert_eq!(c.arrive(1, 500, DEDICATED), Arrival::Run { heeded: true });
        assert_eq!(c.quiet_until, 1500);
        c.ran(1);
        assert_eq!(c.arrive(2, 1499, DEDICATED), Arrival::Run { heeded: false });
        assert_eq!(
            c.quiet_until, 2499,
            "an unheeded command restarts the second"
        );
        c.ran(2);
        assert_eq!(c.arrive(3, 2499, DEDICATED), Arrival::Run { heeded: true });
    }

    #[test]
    fn flood_protection_spares_listen_servers_joining_clients_and_when_off() {
        for guard in [
            Guard {
                listen: true,
                ..DEDICATED
            },
            Guard {
                active: false,
                ..DEDICATED
            },
            Guard {
                enabled: false,
                ..DEDICATED
            },
        ] {
            let mut c = Commands {
                last_run: 1,
                quiet_until: 1000,
            };
            assert_eq!(c.arrive(2, 0, guard), Arrival::Run { heeded: true });
            assert_eq!(c.quiet_until, 1000);
        }
    }
}
