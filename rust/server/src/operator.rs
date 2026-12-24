//! Operator commands I (M3.9a scaffold): what `status`,
//! `serverinfo`, `systeminfo`, `dumpuser`, `say`, `tell`,
//! `sayto`, `sectorlist`, `heartbeat` and `killserver` do,
//! composed over the domain state in [`Server`].
//!
//! Why a new module rather than `console.rs`: that module is
//! the chat-line decision (`console_line`, `sayto_seat`), as
//! `status.rs` is the table layout and `seats.rs` the lookup
//! rules. This module is the command composition over live
//! seats, clocks and sectors that asks those decisions, the
//! way `ucmds.rs` composes `purity`/`download` over seats.
//! The decision modules are untouched by this slice; the
//! gate re-roots (status-table, seat-lookup, console-chat)
//! drive this composition crates-native against the C
//! reference arms.
//!
//! Reference: sv_ccmds.c `SV_GetPlayerByHandle` (:44,
//! reference arm `IDT3_C_SEATS`), `SV_GetPlayerByNum` (:139),
//! `SV_Status_f` (:1649, `IDT3_C_STATUS`), `SV_ConSay_f`
//! (:1755), `SV_ConTell_f` (:1788), `SV_ConSayto_f` (:1829)
//! (`IDT3_C_CONSAY`), `SV_Heartbeat_f` (:2003),
//! `SV_Serverinfo_f` (:2015), `SV_Systeminfo_f` (:2034),
//! `SV_DumpUser_f` (:2053), `SV_KillServer_f` (:2083),
//! registration `SV_AddOperatorCommands` (:2140; `say`/
//! `tell`/`sayto` only when dedicated, :2180); sv_world.c
//! `SV_SectorList_f` (:84, `IDT3_C_SECTORS`); sv_main.c
//! `SV_SendServerCommand` (:227: a composed command longer
//! than 1022 bytes is not sent at all, broadcast posts to
//! every seat in order); common.c `Info_Print` (:546,
//! `IDT3_C_INFOPRINT`, over `netcode::info::listing`) and
//! `Com_FieldStringToPlayerName` (:3903, the `sayto` hex
//! name decode). Command fallthrough order is cmd.c
//! `Cmd_ExecuteString` (:762): registered commands, cvars,
//! client game, server game, ui, forward.
//!
//! Quirks the fill must keep, byte for byte:
//! - every command but `heartbeat`/`killserver`/`sectorlist`
//!   answers `Server is not running.\n` when not running,
//!   before any usage line; `heartbeat` only arms the stamp
//!   (`next_heartbeat = -9999999`), `sectorlist` prints 64
//!   lines regardless, `killserver` always shuts down.
//! - `status` prints head, one row per non-free seat under
//!   the seat limit, then a trailing blank line. Score and
//!   spelled address are facts (guest `persistant[PERS_SCORE]`
//!   and `NET_AdrToString`, E7: Rust never spells addresses).
//! - lookup refusals are lines, except not-running, which is
//!   silent in `SV_GetPlayerByHandle`/`ByNum` (the calling
//!   command's own running check prints first where C has
//!   one; `dumpuser`/`tell` do, M3.9b's kicks reuse this).
//! - chat prints the console line, then posts
//!   `chat "<line>"`; the post is refused whole when the
//!   composed command exceeds 1022 bytes, the print is not.
//!   Broadcast posts to every seat under the limit, free
//!   ones included (the outbox refuses unprimed seats).
//! - `sayto` decodes `\0xXX` hex escapes in the typed name
//!   (cut to `MAX_NAME_LENGTH - 1` bytes) before the plain
//!   name match, and quotes the decoded name on a miss.

use alloc::vec::Vec;

use formats::words::Tokens;

use crate::lobby::Line;
use crate::server::Server;

/// Plain values one operator command is judged with, read by
/// the host from the runtime console and the guest. Never
/// cvar pointers, never a spelled address Rust made (E7).
#[derive(Clone, Copy, Debug)]
pub struct OperatorFacts<'a> {
    /// `com_sv_running->integer != 0`.
    pub running: bool,
    /// `sv_mapname->string`, for the status head.
    pub map_name: &'a [u8],
    /// `sv_maxclients->integer` as a seat count: commands
    /// scan seats `0..seat_limit`, clamped to the seats the
    /// server has. Lookup scans also cap at `MAX_CLIENTS`
    /// (64) as the product arm's name table does.
    pub seat_limit: usize,
    /// Each seat's score by index
    /// (`SV_GameClientNum(i)->persistant[PERS_SCORE]`, read
    /// from the guest by the caller); past the end, zero.
    pub scores: &'a [i32],
    /// Each seat's address spelled by the caller
    /// (`NET_AdrToString(cl->netchan.remoteAddress)`, bot
    /// seats included as C spells `NA_BOT`); past the end,
    /// empty.
    pub addresses: &'a [&'a [u8]],
    /// `Cvar_InfoString(CVAR_SERVERINFO)`.
    pub serverinfo: &'a [u8],
    /// `Cvar_InfoString_Big(CVAR_SYSTEMINFO)`.
    pub systeminfo: &'a [u8],
}

/// One thing an operator command asks the host to do, in
/// C's order. Prints and posts interleave: a chat post that
/// overflows drops its seat, and the pending list and drop
/// lines print after the chat's own console line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperatorEffect {
    /// `Com_Printf` of one composed chunk (may hold several
    /// lines: the status head, an info listing).
    Print(Line),
    /// `SV_SendServerCommand`: `seat: None` broadcasts to
    /// every seat under the limit in order, `Some` posts to
    /// that seat. The host posts through the domain outbox
    /// sequencing and performs overflow drops.
    Post {
        seat: Option<usize>,
        command: Vec<u8>,
    },
    /// `SV_Shutdown("killserver")`: may raise and re-enter,
    /// so the host returns it as a request and no Rust frame
    /// is live while it runs (M3.10 owns the sequence).
    KillServer,
}

/// How one operator command settled: its effects in order.
/// `heartbeat` has none; it arms the domain clock directly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperatorOutcome {
    pub effects: Vec<OperatorEffect>,
}

/// What asking for a player found (`SV_GetPlayerByHandle` /
/// `SV_GetPlayerByNum`): the seat, or the refusal lines C
/// prints (empty when not running: silent there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerLookup {
    Seat(usize),
    Refused(Vec<Line>),
}

impl Server {
    /// One operator command line, tokenized as the console
    /// tokenized it (`Cmd_Argv`/`Cmd_Args`/`Cmd_ArgsFrom`
    /// over [`Tokens`]). `None` when the name is not one of
    /// this slice's commands: the host then offers the line
    /// to the game (`SV_GameCommand`) as cmd.c does. Name
    /// matching ignores ASCII case, as the command list does.
    /// `say`/`tell`/`sayto` are recognized here regardless;
    /// registration (dedicated only) is the host's gate, so
    /// an unregistered chat name never reaches this.
    pub fn operator_command(
        &mut self,
        line: &Tokens,
        facts: &OperatorFacts<'_>,
    ) -> Option<OperatorOutcome> {
        let _ = (line, facts);
        todo!("M3.9a: operator commands I")
    }

    /// `SV_GetPlayerByHandle`: `handle` is `Cmd_Argv(1)`,
    /// `None` when the line has no second word. Shared with
    /// M3.9b (`kick`, `banUser`, `dumpuser` here).
    pub fn player_by_handle(
        &self,
        handle: Option<&[u8]>,
        running: bool,
        seat_limit: usize,
    ) -> PlayerLookup {
        let _ = (handle, running, seat_limit);
        todo!("M3.9a: operator commands I")
    }

    /// `SV_GetPlayerByNum`: `text` is `Cmd_Argv(1)`, `None`
    /// when the line has no second word. Shared with M3.9b
    /// (`kicknum`/`clientkick`, `banClient`, `tell` here).
    pub fn player_by_number(
        &self,
        text: Option<&[u8]>,
        running: bool,
        seat_limit: usize,
    ) -> PlayerLookup {
        let _ = (text, running, seat_limit);
        todo!("M3.9a: operator commands I")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{SeatOccupant, SeatState};
    use alloc::vec;

    fn tokens(line: &[u8]) -> Tokens {
        let mut t = Tokens::default();
        t.split(line, false);
        t
    }

    fn facts<'a>(scores: &'a [i32], addresses: &'a [&'a [u8]]) -> OperatorFacts<'a> {
        OperatorFacts {
            running: true,
            map_name: b"aggressor",
            seat_limit: 4,
            scores,
            addresses,
            serverinfo: b"\\sv_hostname\\test\\fraglimit\\20",
            systeminfo: b"\\timescale\\1\\sv_cheats\\0",
        }
    }

    /// Four seats: active human, connecting, zombie bot, free.
    fn seated() -> Server {
        let mut server = Server::new();
        server.resize(4, 0);
        let seats = server.seats_mut();
        seats[0].state = SeatState::Active;
        seats[0].name = b"^1Ang^7elyss".to_vec();
        seats[0].settings.rate = 25000;
        seats[0].timing.ping = 48;
        seats[0].userinfo = b"\\name\\^1Ang^7elyss\\rate\\25000\\dangling".to_vec();
        seats[1].state = SeatState::Connected;
        seats[1].name = b"Beret".to_vec();
        seats[1].settings.rate = 8000;
        seats[2].state = SeatState::Zombie;
        seats[2].occupant = SeatOccupant::Bot;
        seats[2].name = b"Bot".to_vec();
        server
    }

    fn printed(outcome: &OperatorOutcome) -> Vec<u8> {
        let mut text = Vec::new();
        for effect in &outcome.effects {
            if let OperatorEffect::Print(line) = effect {
                assert!(!line.developer);
                text.extend_from_slice(&line.text);
            }
        }
        text
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn status_rows_for_seat_states() {
        let mut server = seated();
        let scores = [12, 0, -3, 0];
        let addresses: [&[u8]; 4] = [b"10.0.0.1:27960", b"10.0.0.2:27960", b"bot", b""];
        let outcome = server
            .operator_command(&tokens(b"status"), &facts(&scores, &addresses))
            .expect("status is ours");
        let text = printed(&outcome);
        assert!(text.starts_with(b"map: aggressor\ncl score ping name "));
        assert!(text.windows(7).any(|w| w == b" 48 ^1A"));
        assert!(text.windows(4).any(|w| w == b"CON "));
        assert!(text.windows(4).any(|w| w == b"ZMB "));
        assert!(text.ends_with(b"\n\n"), "trailing blank line");
        assert_eq!(text.iter().filter(|&&b| b == b'\n').count(), 3 + 3 + 1);
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn not_running_answers_before_usage() {
        let mut server = seated();
        let mut f = facts(&[], &[]);
        f.running = false;
        for line in [
            &b"status"[..],
            b"serverinfo",
            b"systeminfo",
            b"dumpuser",
            b"say hi",
            b"tell",
            b"sayto",
        ] {
            let outcome = server.operator_command(&tokens(line), &f).expect("ours");
            assert_eq!(printed(&outcome), b"Server is not running.\n", "{line:?}");
        }
        // sectorlist, heartbeat and killserver do not check.
        let outcome = server.operator_command(&tokens(b"sectorlist"), &f).unwrap();
        assert_eq!(
            printed(&outcome).iter().filter(|&&b| b == b'\n').count(),
            64
        );
        let outcome = server.operator_command(&tokens(b"heartbeat"), &f).unwrap();
        assert!(outcome.effects.is_empty());
        assert_eq!(server.clocks().next_heartbeat, -9_999_999);
        let outcome = server.operator_command(&tokens(b"killserver"), &f).unwrap();
        assert_eq!(outcome.effects, vec![OperatorEffect::KillServer]);
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn lookup_refusal_lines() {
        let server = seated();
        assert_eq!(
            server.player_by_handle(None, true, 4),
            PlayerLookup::Refused(vec![Line {
                developer: false,
                text: b"No player specified.\n".to_vec(),
            }])
        );
        assert_eq!(
            server.player_by_handle(Some(b"angelyss"), true, 4),
            PlayerLookup::Seat(0)
        );
        assert_eq!(
            server.player_by_handle(Some(b"Nobody"), true, 4),
            PlayerLookup::Refused(vec![Line {
                developer: false,
                text: b"Player Nobody is not on the server\n".to_vec(),
            }])
        );
        // Not running is silent in the lookup itself.
        assert_eq!(
            server.player_by_handle(Some(b"angelyss"), false, 4),
            PlayerLookup::Refused(Vec::new())
        );
        for (text, line) in [
            (&b"x"[..], &b"Bad slot number: x\n"[..]),
            (b"9", b"Bad client slot: 9\n"),
            (b"3", b"Client 3 is not active\n"),
        ] {
            assert_eq!(
                server.player_by_number(Some(text), true, 4),
                PlayerLookup::Refused(vec![Line {
                    developer: false,
                    text: line.to_vec(),
                }])
            );
        }
        assert_eq!(
            server.player_by_number(Some(b"1"), true, 4),
            PlayerLookup::Seat(1)
        );
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn dumpuser_and_info_listings() {
        let mut server = seated();
        let f = facts(&[], &[]);
        let outcome = server
            .operator_command(&tokens(b"dumpuser angelyss"), &f)
            .unwrap();
        let text = printed(&outcome);
        assert!(text.starts_with(b"userinfo\n--------\nname                "));
        assert!(text.ends_with(b"dangling            MISSING VALUE\n"));
        let outcome = server.operator_command(&tokens(b"dumpuser"), &f).unwrap();
        assert_eq!(printed(&outcome), b"Usage: dumpuser <userid>\n");
        let outcome = server
            .operator_command(&tokens(b"dumpuser a b"), &f)
            .unwrap();
        assert_eq!(printed(&outcome), b"Usage: dumpuser <userid>\n");
        let outcome = server.operator_command(&tokens(b"serverinfo"), &f).unwrap();
        assert!(
            printed(&outcome).starts_with(b"Server info settings:\nsv_hostname         test\n")
        );
        let outcome = server.operator_command(&tokens(b"systeminfo"), &f).unwrap();
        assert!(printed(&outcome).starts_with(b"System info settings:\ntimescale           1\n"));
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn say_prints_then_broadcasts_chat() {
        let mut server = seated();
        let f = facts(&[], &[]);
        let outcome = server
            .operator_command(&tokens(b"say \"hello all\""), &f)
            .unwrap();
        assert_eq!(printed(&outcome), b"console: hello all\n");
        assert_eq!(
            outcome.effects[1],
            OperatorEffect::Post {
                seat: None,
                command: b"chat \"console: hello all\"".to_vec(),
            }
        );
        // No words: silent, no post.
        let outcome = server.operator_command(&tokens(b"say"), &f).unwrap();
        assert!(outcome.effects.is_empty());
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn tell_and_sayto_target_one_seat() {
        let mut server = seated();
        let f = facts(&[], &[]);
        let outcome = server
            .operator_command(&tokens(b"tell 1 psst"), &f)
            .unwrap();
        assert_eq!(printed(&outcome), b"console_tell: psst\n");
        assert!(matches!(
            outcome.effects[1],
            OperatorEffect::Post { seat: Some(1), .. }
        ));
        let outcome = server.operator_command(&tokens(b"tell 1"), &f).unwrap();
        assert_eq!(printed(&outcome), b"Usage: tell <client number> <text>\n");
        // Hex escape in the typed name: \0x42 is 'B'.
        let outcome = server
            .operator_command(&tokens(b"sayto \\0x42eret psst"), &f)
            .unwrap();
        assert!(matches!(
            outcome.effects[1],
            OperatorEffect::Post { seat: Some(1), .. }
        ));
        let outcome = server
            .operator_command(&tokens(b"sayto Nobody psst"), &f)
            .unwrap();
        assert_eq!(printed(&outcome), b"No such player name: Nobody.\n");
        let outcome = server.operator_command(&tokens(b"sayto x"), &f).unwrap();
        assert_eq!(printed(&outcome), b"Usage: sayto <player name> <text>\n");
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn oversize_chat_prints_but_is_not_posted() {
        let mut server = seated();
        let f = facts(&[], &[]);
        let mut line = b"say ".to_vec();
        line.resize(4 + 1100, b'a');
        let outcome = server.operator_command(&tokens(&line), &f).unwrap();
        assert!(!printed(&outcome).is_empty());
        assert!(
            !outcome
                .effects
                .iter()
                .any(|e| matches!(e, OperatorEffect::Post { .. })),
            "composed chat over 1022 bytes is refused whole"
        );
    }

    #[test]
    #[ignore = "M3.9a fill"]
    fn unknown_names_are_not_ours() {
        let mut server = seated();
        let f = facts(&[], &[]);
        for line in [&b"addbot angelyss"[..], b"kick 1", b"map aggressor", b""] {
            assert!(
                server.operator_command(&tokens(line), &f).is_none(),
                "{line:?} falls through to the game"
            );
        }
        // Case does not matter, as in the command list.
        assert!(server.operator_command(&tokens(b"STATUS"), &f).is_some());
    }
}
