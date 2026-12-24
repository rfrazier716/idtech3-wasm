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

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use formats::words::Tokens;

use crate::console::{self, Address};
use crate::lobby::Line;
use crate::seats::{self, Named};
use crate::server::{SeatState, Server};
use crate::status::{self, Presence, Sitting};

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

/// The commands this slice answers, lower-case; matching
/// ignores ASCII case as the command list does.
const COMMANDS: [&[u8]; 10] = [
    b"heartbeat",
    b"status",
    b"serverinfo",
    b"systeminfo",
    b"dumpuser",
    b"sectorlist",
    b"killserver",
    b"say",
    b"tell",
    b"sayto",
];

/// `MAX_CLIENTS`: lookup and sayto scans cap here, as the
/// product arms' name tables do.
const MAX_CLIENTS: usize = 64;

/// `MAX_NAME_LENGTH - 1`: the decoded sayto name is cut here.
const NAME_CUT: usize = 31;

/// A composed server command longer than this is not sent
/// at all (`SV_SendServerCommand`, sv_main.c:243).
const COMMAND_LIMIT: usize = 1022;

fn print(text: Vec<u8>) -> OperatorEffect {
    OperatorEffect::Print(Line {
        developer: false,
        text,
    })
}

fn outcome(effects: Vec<OperatorEffect>) -> Option<OperatorOutcome> {
    Some(OperatorOutcome { effects })
}

fn not_running() -> Option<OperatorOutcome> {
    outcome(vec![print(b"Server is not running.\n".to_vec())])
}

/// One info string listed as `Info_Print` lists it: the key
/// padded to 20 columns, a space, then the value, or
/// `MISSING VALUE` for a dangling last key (common.c:546).
fn info_listing(info: &[u8], out: &mut Vec<u8>) {
    for listed in netcode::info::listing(info) {
        out.extend_from_slice(listed.key);
        out.resize(out.len() + listed.pad + 1, b' ');
        match listed.value {
            Some(value) => out.extend_from_slice(value),
            None => out.extend_from_slice(b"MISSING VALUE"),
        }
        out.push(b'\n');
        if listed.value.is_none() {
            break;
        }
    }
}

/// `Com_HexStrToInt` over the four bytes after a backslash
/// (q_shared.c:702, read through a 5-byte buffer in
/// `Com_FieldStringToPlayerName`, common.c:3903): `0x` and
/// one or two hex digits, nothing else.
fn hex_escape(rest: &[u8]) -> Option<u8> {
    let hex = &rest[..rest.len().min(4)];
    if hex.len() < 3 || hex[0] != b'0' || hex[1] != b'x' {
        return None;
    }
    let mut value = 0u8;
    for &digit in &hex[2..] {
        let digit = match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            b'A'..=b'F' => digit - b'A' + 10,
            _ => return None,
        };
        value = value * 16 + digit;
    }
    Some(value)
}

/// `Com_FieldStringToPlayerName`: `\0xXX` escapes decode to
/// the byte they name, a backslash that opens no escape
/// stays, and the result is cut to `MAX_NAME_LENGTH - 1`
/// bytes. A decoded zero ends the name, as it ends the C
/// string the match and the miss line read.
fn decode_name(raw: &[u8]) -> Vec<u8> {
    let mut name = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() && name.len() < NAME_CUT {
        if rest[0] == b'\\'
            && let Some(byte) = hex_escape(&rest[1..])
        {
            if byte == 0 {
                break;
            }
            name.push(byte);
            // The escape is five bytes wide in the raw
            // name however many digits it carried.
            rest = &rest[rest.len().min(5)..];
            continue;
        }
        name.push(rest[0]);
        rest = &rest[1..];
    }
    name
}

impl Server {
    /// Seats a command may scan: the seat limit, clamped to
    /// the seats there are.
    fn scan(&self, seat_limit: usize) -> usize {
        seat_limit.min(self.seats().len())
    }

    /// Occupied seats' names under the lookup cap, `None`
    /// for a free seat, as the decision modules ask.
    fn seat_names(&self, seat_limit: usize) -> Vec<Option<&[u8]>> {
        let scan = self.scan(seat_limit).min(MAX_CLIENTS);
        self.seats()[..scan]
            .iter()
            .map(|seat| (seat.state != SeatState::Free).then_some(&seat.name[..]))
            .collect()
    }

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
        let name = line.arg(0);
        let command = COMMANDS
            .iter()
            .find(|known| known.eq_ignore_ascii_case(name))?;
        match *command {
            b"heartbeat" => {
                self.clocks_mut().next_heartbeat = -9_999_999;
                outcome(Vec::new())
            }
            b"killserver" => outcome(vec![OperatorEffect::KillServer]),
            b"sectorlist" => {
                let mut text = Vec::new();
                for sector in 0..64 {
                    text.extend_from_slice(
                        format!(
                            "sector {sector}: {} entities\n",
                            self.sectors().count(sector)
                        )
                        .as_bytes(),
                    );
                }
                outcome(vec![print(text)])
            }
            _ if !facts.running => not_running(),
            b"status" => {
                let mut effects = Vec::new();
                let mut head = Vec::new();
                status::status_head(facts.map_name, &mut head);
                effects.push(print(head));
                for seat in 0..self.scan(facts.seat_limit) {
                    let slot = &self.seats()[seat];
                    if slot.state == SeatState::Free {
                        continue;
                    }
                    let presence = match slot.state {
                        SeatState::Connected => Presence::Connecting,
                        SeatState::Zombie => Presence::Leaving,
                        _ => Presence::Playing {
                            ping: slot.timing.ping,
                        },
                    };
                    let mut row = Vec::new();
                    status::status_line(
                        &Sitting {
                            seat: seat as i32,
                            score: facts.scores.get(seat).copied().unwrap_or(0),
                            presence,
                            name: &slot.name,
                            address: facts.addresses.get(seat).copied().unwrap_or(&[]),
                            rate: slot.settings.rate,
                        },
                        &mut row,
                    );
                    effects.push(print(row));
                }
                effects.push(print(b"\n".to_vec()));
                outcome(effects)
            }
            b"serverinfo" | b"systeminfo" => {
                let (heading, info): (&[u8], &[u8]) = if *command == b"serverinfo" {
                    (b"Server info settings:\n", facts.serverinfo)
                } else {
                    (b"System info settings:\n", facts.systeminfo)
                };
                let mut text = heading.to_vec();
                info_listing(info, &mut text);
                outcome(vec![print(text)])
            }
            b"dumpuser" => {
                if line.count() != 2 {
                    return outcome(vec![print(b"Usage: dumpuser <userid>\n".to_vec())]);
                }
                match self.player_by_handle(Some(line.arg(1)), true, facts.seat_limit) {
                    PlayerLookup::Refused(lines) => {
                        outcome(lines.into_iter().map(OperatorEffect::Print).collect())
                    }
                    PlayerLookup::Seat(seat) => {
                        let mut text = b"userinfo\n--------\n".to_vec();
                        info_listing(&self.seats()[seat].userinfo.clone(), &mut text);
                        outcome(vec![print(text)])
                    }
                }
            }
            b"say" => {
                if line.count() < 2 {
                    return outcome(Vec::new());
                }
                outcome(self.chat(Address::Everyone, None, &line.args()))
            }
            b"tell" => {
                if line.count() < 3 {
                    return outcome(vec![print(
                        b"Usage: tell <client number> <text>\n".to_vec(),
                    )]);
                }
                match self.player_by_number(Some(line.arg(1)), true, facts.seat_limit) {
                    PlayerLookup::Refused(lines) => {
                        outcome(lines.into_iter().map(OperatorEffect::Print).collect())
                    }
                    PlayerLookup::Seat(seat) => {
                        outcome(self.chat(Address::Seat, Some(seat), &line.args_from(2)))
                    }
                }
            }
            b"sayto" => {
                if line.count() < 3 {
                    return outcome(vec![print(b"Usage: sayto <player name> <text>\n".to_vec())]);
                }
                let name = decode_name(line.arg(1));
                match console::sayto_seat(&name, &self.seat_names(facts.seat_limit)) {
                    None => {
                        let mut text = b"No such player name: ".to_vec();
                        text.extend_from_slice(&name);
                        text.extend_from_slice(b".\n");
                        outcome(vec![print(text)])
                    }
                    Some(seat) => {
                        outcome(self.chat(Address::Named, Some(seat), &line.args_from(2)))
                    }
                }
            }
            _ => unreachable!("the table above is the match"),
        }
    }

    /// The chat effects in C's order: the console line
    /// printed, then `chat "<line>"` posted, unless the
    /// composed command exceeds the send limit, which
    /// refuses the post whole and never the print.
    fn chat(&self, to: Address, seat: Option<usize>, words: &[u8]) -> Vec<OperatorEffect> {
        let mut line = Vec::new();
        console::console_line(to, words, &mut line);
        let mut printed = line.clone();
        printed.push(b'\n');
        let mut effects = vec![print(printed)];
        let mut command = b"chat \"".to_vec();
        command.extend_from_slice(&line);
        command.push(b'"');
        if command.len() <= COMMAND_LIMIT {
            effects.push(OperatorEffect::Post { seat, command });
        }
        effects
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
        if !running {
            return PlayerLookup::Refused(Vec::new());
        }
        let Some(handle) = handle else {
            return PlayerLookup::Refused(vec![Line {
                developer: false,
                text: b"No player specified.\n".to_vec(),
            }]);
        };
        match seats::by_handle(handle, &self.seat_names(seat_limit)) {
            Some(seat) => PlayerLookup::Seat(seat),
            None => {
                let mut text = b"Player ".to_vec();
                text.extend_from_slice(handle);
                text.extend_from_slice(b" is not on the server\n");
                PlayerLookup::Refused(vec![Line {
                    developer: false,
                    text,
                }])
            }
        }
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
        if !running {
            return PlayerLookup::Refused(Vec::new());
        }
        let Some(text) = text else {
            return PlayerLookup::Refused(vec![Line {
                developer: false,
                text: b"No player specified.\n".to_vec(),
            }]);
        };
        let scan = self.scan(seat_limit).min(MAX_CLIENTS);
        let occupied: Vec<bool> = self.seats()[..scan]
            .iter()
            .map(|seat| seat.state != SeatState::Free)
            .collect();
        let refused = |text: Vec<u8>| {
            PlayerLookup::Refused(vec![Line {
                developer: false,
                text,
            }])
        };
        match seats::by_number(text, &occupied) {
            Named::Taken(seat) => PlayerLookup::Seat(seat),
            Named::NotANumber => {
                let mut line = b"Bad slot number: ".to_vec();
                line.extend_from_slice(text);
                line.push(b'\n');
                refused(line)
            }
            Named::OutOfRange(number) => {
                refused(format!("Bad client slot: {number}\n").into_bytes())
            }
            Named::Empty(number) => {
                refused(format!("Client {number} is not active\n").into_bytes())
            }
        }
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
    fn dumpuser_and_info_listings() {
        let mut server = seated();
        let f = facts(&[], &[]);
        let outcome = server
            .operator_command(&tokens(b"dumpuser angelyss"), &f)
            .unwrap();
        let text = printed(&outcome);
        assert!(text.starts_with(b"userinfo\n--------\nname                 "));
        assert!(text.ends_with(b"dangling             MISSING VALUE\n"));
        let outcome = server.operator_command(&tokens(b"dumpuser"), &f).unwrap();
        assert_eq!(printed(&outcome), b"Usage: dumpuser <userid>\n");
        let outcome = server
            .operator_command(&tokens(b"dumpuser a b"), &f)
            .unwrap();
        assert_eq!(printed(&outcome), b"Usage: dumpuser <userid>\n");
        let outcome = server.operator_command(&tokens(b"serverinfo"), &f).unwrap();
        assert!(
            printed(&outcome).starts_with(b"Server info settings:\nsv_hostname          test\n")
        );
        let outcome = server.operator_command(&tokens(b"systeminfo"), &f).unwrap();
        assert!(printed(&outcome).starts_with(b"System info settings:\ntimescale            1\n"));
    }

    #[test]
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
