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

//!
//! Operator commands II (M3.9b scaffold): `kick`, `kickall`,
//! `kickbots`, `kicknum`/`clientkick`, `banUser`/`banClient`,
//! `map`/`devmap`/`spmap`/`spdevmap` and `map_restart`,
//! composed over the same seats. The decisions already live
//! in `kicks.rs` (`kick`) and `orders.rs` (`map_order`,
//! `map_restart`); this slice is the command composition:
//! running/usage checks, lookup refusals, and effects in
//! C's order. Reference: sv_ccmds.c `SV_Kick_f` (:701
//! product, :539 reference `IDT3_C_KICKS`), `SV_KickBots_f`
//! (:723), `SV_KickAll_f` (:740), `SV_KickNum_f` (:758),
//! `SV_Ban_f` (:800), `SV_BanNum_f` (:862), `SV_Map_f`
//! (:295 product, :217 reference `IDT3_C_MAPORDER`),
//! `SV_MapRestart_f` (:436, order decision :394 product /
//! :343 reference `IDT3_C_MAPRESTART`), registration
//! (:2142: `banUser`/`banClient` only when not standalone,
//! `devmap`/`spmap`/`spdevmap` not in the pre-release demo).
//!
//! Why a second entry ([`Server::operator_orders`]) with
//! its own facts and effects instead of widening
//! [`OperatorFacts`]/[`OperatorEffect`]: the re-rooted
//! M3.9a gate drives (status-table, console-chat) construct
//! `OperatorFacts` literally and match `OperatorEffect`
//! exhaustively, and gate edits are allowed only for checks
//! named in the slice (plan §2.2). Widening either type
//! would break those drives from a slice that may not edit
//! them. The host registers both name tables on the one
//! console and dispatches by index, so the operator sees
//! one command list, as C registers one.
//!
//! Quirks the fill must keep, byte for byte:
//! - `kick`/`kicknum`/`banUser`/`banClient` answer
//!   `Server is not running.\n` before any usage line;
//!   `kickall`/`kickbots` check running and take no
//!   arguments (extra words are ignored, as C ignores
//!   them). `map` and friends never check running: a map
//!   order from a stopped server is how a server starts.
//! - `kick <handle>` refuses the host's seat with
//!   `Cannot kick host player\n`; an unknown handle prints
//!   `Player <handle> is not on the server\n` and only then
//!   gets its second reading (`all`/`allbots`, any case,
//!   sweep). A player actually named `all` is dropped
//!   alone. Drops carry the reason `was kicked`, lowest
//!   seat first, and the host stamps `lastPacketTime`
//!   after each drop (the zombie stamp).
//! - `kicknum`/`clientkick` usage names the typed word:
//!   `Usage: %s <client number>\n` with `Cmd_Argv(0)` as
//!   typed, case included.
//! - `banUser`/`banClient` drop nobody and touch no local
//!   ban list (that is `banaddr` and friends, M2.4's
//!   `Lobby::bans`): once a non-host seat is named, C
//!   resolves the authorize server if needed
//!   (`Resolving authorize.quake3arena.com\n`, then
//!   `... resolved to a.b.c.d:27952\n`, or
//!   `Couldn't resolve address\n` and stop), sends it
//!   `banUser a.b.c.d` out of band with the seat's IPv4
//!   bytes, and prints `<name> was banned from coming
//!   back\n`. A bad authorize address (`NA_BAD`) sends
//!   and prints nothing after the lookup. Resolution and
//!   the send are the host's ([`OrderEffect::BanAuthorize`]);
//!   the seat choice and host refusal are the domain's.
//! - `map <name>`: no argument is silent. The level file
//!   is `maps/<name>.bsp` cut to 63 bytes
//!   ([`map_file_name`]); missing prints
//!   `Can't find map maps/<name>.bsp\n` and nothing else
//!   happens. Present, the order ([`crate::orders::MapOrder`])
//!   rides a spawn request: gametype/warmup/seat-latch
//!   cvar writes before the spawn, `sv_cheats` after it,
//!   in C's order; the sequence is M3.10's.
//! - `map_restart`: same-frame and already-pending are
//!   silent, not-running prints, a delay with warmup off
//!   only schedules (`restart_at` on the map clock plus
//!   the `CS_WARMUP` configstring), changed
//!   maxclients/gametype prints
//!   `variable change -- restarting.\n` and respawns the
//!   current map, otherwise the game restarts in place
//!   with the delay (five unless given) for the denied
//!   drop line M3.10's sequence prints.

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use formats::words::Tokens;

use crate::challenges::kind as peer_kind;
use crate::console::{self, Address};
use crate::kicks::{self, Kick, Link};
use crate::lobby::Line;
use crate::orders::MapOrder;
use crate::orders::{self, Restart, RestartAsk};
use crate::seats::{self, Named};
use crate::server::{SeatOccupant, SeatState, Server};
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

/// Plain values the M3.9b commands are judged with beyond
/// [`OperatorFacts`], read by the host from its console and
/// clocks. Separate from `OperatorFacts` so the M3.9a gate
/// drives keep compiling (see the module docs).
#[derive(Clone, Copy, Debug, Default)]
pub struct OrderFacts {
    /// `sv_gametype->integer`, the running game's type.
    pub gametype: i32,
    /// `Cvar_VariableValue("g_doWarmup") != 0`.
    pub warmup: bool,
    /// `sv_maxclients->modified || sv_gametype->modified`.
    pub changed: bool,
    /// `com_frameTime == sv.serverId`: a restart already
    /// ran in this frame.
    pub same_frame: bool,
    /// The level file [`map_file_name`] names exists
    /// (`FS_ReadFile(expanded, NULL) != -1`), answered by
    /// the host for `Cmd_Argv(1)`; only `map` reads it.
    pub map_present: bool,
}

/// One thing an M3.9b operator command asks the host to
/// do, in C's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderEffect {
    /// `Com_Printf` of one composed chunk.
    Print(Line),
    /// `SV_DropClient(seat, reason)`, then the zombie
    /// stamp `cl->lastPacketTime = svs.time`. The host
    /// drops through `drop_client`, so the game hears
    /// `GAME_CLIENT_DISCONNECT` as C's drop does.
    Drop { seat: usize, reason: Vec<u8> },
    /// The authorize-server half of `banUser`/`banClient`
    /// for a named non-host seat: resolve if needed, send
    /// `banUser a.b.c.d` out of band, print the lines in
    /// the module docs, in that order. Drops nobody.
    BanAuthorize { seat: usize },
    /// `SV_SpawnServer(map, order.kick_bots)` with the
    /// order's cvar writes around it (gametype, warmup,
    /// latched seats before; `sv_cheats` after). May raise
    /// and re-enter, so the host returns it as a request
    /// and M3.10 owns the sequence. `map` is the typed
    /// name cut to `MAX_QPATH - 1` bytes, as C saves it.
    /// `respawn` is the `map_restart` changed-cvars path:
    /// C writes no `sv_cheats` around a respawn spawn
    /// where a plain `map` writes it after (M3.10
    /// scaffold amendment closing the M3.9b flag; the
    /// all-false order alone could not say it).
    Spawn {
        map: Vec<u8>,
        order: MapOrder,
        respawn: bool,
    },
    /// The in-place `map_restart` sequence (snap flag,
    /// server id, game restart, settle frames, every seat
    /// reconnects and re-enters, denied seats dropped with
    /// `SV_MapRestart_f(<delay>): dropped client <i> -
    /// denied!\n`). Host request; M3.10 owns it.
    RestartInPlace { delay: i32 },
    /// `SV_SetConfigstring(CS_WARMUP, "<at>")` for a
    /// scheduled restart; the domain has already set
    /// `clocks.restart_at` when this effect is performed.
    WarmupConfigstring(i32),
}

/// How one M3.9b operator command settled: its effects in
/// order. A silent command (`map` with no argument, a
/// same-frame `map_restart`) has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderOutcome {
    pub effects: Vec<OrderEffect>,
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

/// The M3.9b commands [`Server::operator_orders`]
/// answers, lower-case; matching ignores ASCII case.
/// Registration gating (standalone, demo) is the host's,
/// as chat's dedicated gate is.
const ORDER_COMMANDS: [&[u8]; 12] = [
    b"kick",
    b"kickall",
    b"kickbots",
    b"kicknum",
    b"clientkick",
    b"banuser",
    b"banclient",
    b"map",
    b"devmap",
    b"spmap",
    b"spdevmap",
    b"map_restart",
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

/// The level file a `map` order looks for:
/// `maps/<name>.bsp` composed into `MAX_QPATH` bytes and
/// cut to 63, as `Com_sprintf(expanded, sizeof(expanded),
/// "maps/%s.bsp", map)` cuts it (sv_ccmds.c:228). The host
/// answers [`OrderFacts::map_present`] for this name and
/// the domain prints it on a miss, so both read one
/// composition.
pub fn map_file_name(map: &[u8]) -> Vec<u8> {
    let mut expanded = b"maps/".to_vec();
    expanded.extend_from_slice(map);
    expanded.extend_from_slice(b".bsp");
    expanded.truncate(63);
    expanded
}

/// One M3.9b print effect.
fn order_print(text: Vec<u8>) -> OrderEffect {
    OrderEffect::Print(Line {
        developer: false,
        text,
    })
}

fn order_outcome(effects: Vec<OrderEffect>) -> Option<OrderOutcome> {
    Some(OrderOutcome { effects })
}

fn orders_not_running() -> Option<OrderOutcome> {
    order_outcome(vec![order_print(b"Server is not running.\n".to_vec())])
}

/// The typed map name as C saves it (`Q_strncpyz(mapname,
/// map, MAX_QPATH)`): cut to 63 bytes.
fn saved_map_name(map: &[u8]) -> Vec<u8> {
    map[..map.len().min(63)].to_vec()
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

    /// One M3.9b operator command line, tokenized as the
    /// console tokenized it. `None` when the name is not
    /// one of this slice's commands: the host then offers
    /// the line to [`Server::operator_command`] and the
    /// game, as cmd.c's order does. Name matching ignores
    /// ASCII case, as the command list does; `banUser` and
    /// `banClient` are recognized here regardless, and
    /// registration (not standalone) is the host's gate.
    ///
    /// Fill shape, by family: `kick`/`kickall`/`kickbots`
    /// ask [`kicks::kick`] over the occupied seats under
    /// the limit (link from the occupant: loopback peer is
    /// the host, bot occupant is a bot) and turn
    /// `Kicked` into prints then drops, unknown line
    /// before sweep drops as C prints it inside the
    /// lookup; `kicknum`/`clientkick` look the seat up
    /// with [`Server::player_by_number`] first, then the
    /// same host refusal; `banUser`/`banClient` look up
    /// by handle/number, refuse the host's seat, and emit
    /// [`OrderEffect::BanAuthorize`]; `map` and friends
    /// emit the miss print or [`OrderEffect::Spawn`] with
    /// [`orders::map_order`] over the typed word as typed;
    /// `map_restart` asks [`orders::map_restart`] with
    /// pending from `clocks.restart_at` and time from
    /// `clocks.map_time`, setting `restart_at` itself on
    /// a schedule.
    pub fn operator_orders(
        &mut self,
        line: &Tokens,
        facts: &OperatorFacts<'_>,
        orders: &OrderFacts,
    ) -> Option<OrderOutcome> {
        let name = line.arg(0);
        let command = ORDER_COMMANDS
            .iter()
            .find(|known| known.eq_ignore_ascii_case(name))?;
        match *command {
            b"kickall" | b"kickbots" => {
                if !facts.running {
                    return orders_not_running();
                }
                let what = if *command == b"kickall" {
                    Kick::Everyone
                } else {
                    Kick::Bots
                };
                order_outcome(self.kicked_effects(what, None, facts.seat_limit))
            }
            b"kick" => {
                if !facts.running {
                    return orders_not_running();
                }
                if line.count() != 2 {
                    return order_outcome(vec![order_print(
                        b"Usage: kick <player name>\nkick all = kick everyone\nkick allbots = kick all bots\n"
                            .to_vec(),
                    )]);
                }
                let handle = line.arg(1);
                order_outcome(self.kicked_effects(
                    Kick::Handle(handle),
                    Some(handle),
                    facts.seat_limit,
                ))
            }
            b"kicknum" | b"clientkick" => {
                if !facts.running {
                    return orders_not_running();
                }
                if line.count() != 2 {
                    let mut text = b"Usage: ".to_vec();
                    text.extend_from_slice(name);
                    text.extend_from_slice(b" <client number>\n");
                    return order_outcome(vec![order_print(text)]);
                }
                match self.player_by_number(Some(line.arg(1)), true, facts.seat_limit) {
                    PlayerLookup::Refused(lines) => {
                        order_outcome(lines.into_iter().map(OrderEffect::Print).collect())
                    }
                    PlayerLookup::Seat(seat) => {
                        order_outcome(self.kicked_effects(Kick::Seat(seat), None, facts.seat_limit))
                    }
                }
            }
            b"banuser" | b"banclient" => {
                if !facts.running {
                    return orders_not_running();
                }
                if line.count() != 2 {
                    let usage: &[u8] = if *command == b"banuser" {
                        b"Usage: banUser <player name>\n"
                    } else {
                        b"Usage: banClient <client number>\n"
                    };
                    return order_outcome(vec![order_print(usage.to_vec())]);
                }
                let lookup = if *command == b"banuser" {
                    self.player_by_handle(Some(line.arg(1)), true, facts.seat_limit)
                } else {
                    self.player_by_number(Some(line.arg(1)), true, facts.seat_limit)
                };
                match lookup {
                    PlayerLookup::Refused(lines) => {
                        order_outcome(lines.into_iter().map(OrderEffect::Print).collect())
                    }
                    PlayerLookup::Seat(seat) => {
                        // The host's seat is refused before any
                        // authorize work, as the kick decision
                        // refuses it; nobody is dropped either
                        // way.
                        if self.kicked(Kick::Seat(seat), facts.seat_limit).host {
                            order_outcome(vec![order_print(b"Cannot kick host player\n".to_vec())])
                        } else {
                            order_outcome(vec![OrderEffect::BanAuthorize { seat }])
                        }
                    }
                }
            }
            b"map" | b"devmap" | b"spmap" | b"spdevmap" => {
                if line.count() < 2 {
                    return order_outcome(Vec::new());
                }
                let map = line.arg(1);
                if !orders.map_present {
                    let mut text = b"Can't find map ".to_vec();
                    text.extend_from_slice(&map_file_name(map));
                    text.push(b'\n');
                    return order_outcome(vec![order_print(text)]);
                }
                order_outcome(vec![OrderEffect::Spawn {
                    map: saved_map_name(map),
                    order: orders::map_order(name, orders.gametype),
                    respawn: false,
                }])
            }
            b"map_restart" => {
                let ask = RestartAsk {
                    same_frame: orders.same_frame,
                    running: facts.running,
                    pending: self.clocks.restart_at != 0,
                    delay: (line.count() > 1).then(|| line.arg(1)),
                    warmup: orders.warmup,
                    changed: orders.changed,
                    time: self.clocks.map_time,
                };
                match orders::map_restart(ask) {
                    Restart::Ignored => order_outcome(Vec::new()),
                    Restart::NotRunning => orders_not_running(),
                    Restart::After(at) => {
                        self.clocks.restart_at = at;
                        order_outcome(vec![OrderEffect::WarmupConfigstring(at)])
                    }
                    Restart::Respawn => order_outcome(vec![
                        order_print(b"variable change -- restarting.\n".to_vec()),
                        OrderEffect::Spawn {
                            map: saved_map_name(facts.map_name),
                            // `SV_SpawnServer(mapname, qfalse)`
                            // with no cvar writes around it; the
                            // order says exactly that (no
                            // gametype, no warmup/seat latch, no
                            // bot kick). `cheats: false` is the
                            // one field C does not write here:
                            // M3.10's spawn sequence must not
                            // write `sv_cheats` for a respawn.
                            order: MapOrder {
                                single_player: false,
                                cheats: false,
                                kick_bots: false,
                                gametype: None,
                            },
                            respawn: true,
                        },
                    ]),
                    Restart::InPlace => order_outcome(vec![OrderEffect::RestartInPlace {
                        delay: orders::restart_delay(ask.delay),
                    }]),
                }
            }
            _ => unreachable!("the table above is the match"),
        }
    }

    /// Occupied seats under the limit as the kick decision
    /// asks: name and link (loopback peer is the host, bot
    /// occupant is a bot), `None` for a free seat.
    fn kick_seats(&self, seat_limit: usize) -> Vec<Option<kicks::Seat<'_>>> {
        let scan = self.scan(seat_limit);
        self.seats()[..scan]
            .iter()
            .map(|seat| {
                (seat.state != SeatState::Free).then(|| {
                    let link = match seat.occupant {
                        SeatOccupant::Bot => Link::Bot,
                        SeatOccupant::Client(peer) if peer.kind == peer_kind::LOOPBACK => {
                            Link::Host
                        }
                        _ => Link::Other,
                    };
                    (&seat.name[..], link)
                })
            })
            .collect()
    }

    /// The kick decision over the live seats.
    fn kicked(&self, what: Kick<'_>, seat_limit: usize) -> kicks::Kicked {
        kicks::kick(what, &self.kick_seats(seat_limit))
    }

    /// A kick decision as effects in C's order: the
    /// unknown-player line (inside the lookup, before any
    /// sweep drops), the host refusal, then the drops,
    /// lowest seat first, each carrying `was kicked`.
    fn kicked_effects(
        &self,
        what: Kick<'_>,
        handle: Option<&[u8]>,
        seat_limit: usize,
    ) -> Vec<OrderEffect> {
        let kicked = self.kicked(what, seat_limit);
        let mut effects = Vec::new();
        if kicked.unknown {
            let mut text = b"Player ".to_vec();
            text.extend_from_slice(handle.unwrap_or_default());
            text.extend_from_slice(b" is not on the server\n");
            effects.push(order_print(text));
        }
        if kicked.host {
            effects.push(order_print(b"Cannot kick host player\n".to_vec()));
        }
        for seat in kicked.drop {
            effects.push(OrderEffect::Drop {
                seat,
                reason: b"was kicked".to_vec(),
            });
        }
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::challenges::{Peer, kind as peer_kind};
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
        for line in [&b"addbot angelyss"[..], b"rehashbans", b""] {
            assert!(
                server.operator_command(&tokens(line), &f).is_none(),
                "{line:?} falls through to the game"
            );
        }
        // Case does not matter, as in the command list.
        assert!(server.operator_command(&tokens(b"STATUS"), &f).is_some());
    }

    // M3.9b acceptance tests. Five seats: host loopback,
    // human, bot, free, and a human actually named "all".
    fn room() -> Server {
        let mut server = Server::new();
        server.resize(5, 0);
        let peer = |kind: u8, last: u8| {
            SeatOccupant::Client(Peer {
                kind,
                address: [10, 0, 0, last, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                port: 27960,
                scope: 0,
            })
        };
        let seats = server.seats_mut();
        seats[0].state = SeatState::Active;
        seats[0].occupant = peer(peer_kind::LOOPBACK, 0);
        seats[0].name = b"Host".to_vec();
        seats[1].state = SeatState::Active;
        seats[1].occupant = peer(peer_kind::IP, 1);
        seats[1].name = b"Ann".to_vec();
        seats[2].state = SeatState::Active;
        seats[2].occupant = SeatOccupant::Bot;
        seats[2].name = b"Sarge".to_vec();
        seats[4].state = SeatState::Connected;
        seats[4].occupant = peer(peer_kind::IP, 4);
        seats[4].name = b"all".to_vec();
        server
    }

    fn order_facts() -> OrderFacts {
        OrderFacts {
            gametype: 0,
            warmup: false,
            changed: false,
            same_frame: false,
            map_present: true,
        }
    }

    fn order_printed(outcome: &OrderOutcome) -> Vec<u8> {
        let mut text = Vec::new();
        for effect in &outcome.effects {
            if let OrderEffect::Print(line) = effect {
                assert!(!line.developer);
                text.extend_from_slice(&line.text);
            }
        }
        text
    }

    fn drops(outcome: &OrderOutcome) -> Vec<usize> {
        outcome
            .effects
            .iter()
            .filter_map(|effect| match effect {
                OrderEffect::Drop { seat, reason } => {
                    assert_eq!(reason, b"was kicked");
                    Some(*seat)
                }
                _ => None,
            })
            .collect()
    }

    fn orders(server: &mut Server, line: &[u8]) -> OrderOutcome {
        let mut f = facts(&[], &[]);
        f.seat_limit = 5;
        server
            .operator_orders(&tokens(line), &f, &order_facts())
            .expect("ours")
    }

    #[test]
    fn kick_by_handle_and_sweep_words() {
        let mut server = room();
        // A player named "all" is dropped alone; the
        // keyword is never reached and nothing is printed.
        let outcome = orders(&mut server, b"kick all");
        assert_eq!(drops(&outcome), vec![4]);
        assert!(order_printed(&outcome).is_empty());
        // Unknown handle: the line prints, then "allbots"
        // still sweeps the bots.
        let outcome = orders(&mut server, b"kick ALLBOTS");
        assert_eq!(
            order_printed(&outcome),
            b"Player ALLBOTS is not on the server\n"
        );
        assert_eq!(drops(&outcome), vec![2]);
        // Unknown and not a sweep word: line only.
        let outcome = orders(&mut server, b"kick Nobody");
        assert_eq!(
            order_printed(&outcome),
            b"Player Nobody is not on the server\n"
        );
        assert!(drops(&outcome).is_empty());
        // The host's seat is refused, by name and number.
        for line in [&b"kick Host"[..], b"kick 0"] {
            let outcome = orders(&mut server, line);
            assert_eq!(order_printed(&outcome), b"Cannot kick host player\n");
            assert!(drops(&outcome).is_empty());
        }
        // Usage, and not-running before usage.
        let outcome = orders(&mut server, b"kick");
        assert_eq!(
            order_printed(&outcome),
            b"Usage: kick <player name>\nkick all = kick everyone\nkick allbots = kick all bots\n"
        );
        let outcome = orders(&mut server, b"kick a b");
        assert!(order_printed(&outcome).starts_with(b"Usage: kick"));
    }

    #[test]
    fn kickall_and_kickbots_sweep() {
        let mut server = room();
        let outcome = orders(&mut server, b"kickall");
        assert_eq!(drops(&outcome), vec![1, 2, 4], "everyone but the host");
        let outcome = orders(&mut server, b"kickbots extra words ignored");
        assert_eq!(drops(&outcome), vec![2]);
        // Not running answers first, arguments or not.
        let mut f = facts(&[], &[]);
        f.seat_limit = 5;
        f.running = false;
        for line in [
            &b"kickall"[..],
            b"kickbots",
            b"kick",
            b"kicknum",
            b"banUser",
        ] {
            let outcome = server
                .operator_orders(&tokens(line), &f, &order_facts())
                .expect("ours");
            assert_eq!(
                order_printed(&outcome),
                b"Server is not running.\n",
                "{line:?}"
            );
            assert!(drops(&outcome).is_empty());
        }
    }

    #[test]
    fn kicknum_drops_or_refuses() {
        let mut server = room();
        let outcome = orders(&mut server, b"kicknum 1");
        assert_eq!(drops(&outcome), vec![1]);
        assert!(order_printed(&outcome).is_empty());
        let outcome = orders(&mut server, b"clientkick 0");
        assert_eq!(order_printed(&outcome), b"Cannot kick host player\n");
        assert!(drops(&outcome).is_empty());
        // Usage names the typed word, case included.
        let outcome = orders(&mut server, b"KickNum");
        assert_eq!(order_printed(&outcome), b"Usage: KickNum <client number>\n");
        let outcome = orders(&mut server, b"clientkick 1 2");
        assert_eq!(
            order_printed(&outcome),
            b"Usage: clientkick <client number>\n"
        );
        // Lookup refusals ride through byte-exact.
        for (line, text) in [
            (&b"kicknum x"[..], &b"Bad slot number: x\n"[..]),
            (b"kicknum 9", b"Bad client slot: 9\n"),
            (b"kicknum 3", b"Client 3 is not active\n"),
        ] {
            let outcome = orders(&mut server, line);
            assert_eq!(order_printed(&outcome), text, "{line:?}");
            assert!(drops(&outcome).is_empty());
        }
    }

    #[test]
    fn ban_names_a_seat_and_drops_nobody() {
        let mut server = room();
        let outcome = orders(&mut server, b"banUser Ann");
        assert_eq!(outcome.effects, vec![OrderEffect::BanAuthorize { seat: 1 }]);
        let outcome = orders(&mut server, b"banClient 2");
        assert_eq!(outcome.effects, vec![OrderEffect::BanAuthorize { seat: 2 }]);
        // The host's seat is refused before any authorize
        // work, by name and by number.
        for line in [&b"banUser Host"[..], b"banClient 0"] {
            let outcome = orders(&mut server, line);
            assert_eq!(order_printed(&outcome), b"Cannot kick host player\n");
            assert!(
                !outcome
                    .effects
                    .iter()
                    .any(|e| matches!(e, OrderEffect::BanAuthorize { .. }))
            );
        }
        let outcome = orders(&mut server, b"banUser");
        assert_eq!(order_printed(&outcome), b"Usage: banUser <player name>\n");
        let outcome = orders(&mut server, b"banClient");
        assert_eq!(
            order_printed(&outcome),
            b"Usage: banClient <client number>\n"
        );
        let outcome = orders(&mut server, b"banUser Nobody");
        assert_eq!(
            order_printed(&outcome),
            b"Player Nobody is not on the server\n"
        );
    }

    #[test]
    fn map_orders_spawn_or_refuse() {
        let mut server = room();
        // No argument is silent, running or not.
        let outcome = orders(&mut server, b"map");
        assert!(outcome.effects.is_empty());
        // Missing level: the composed name prints, nothing
        // else happens.
        let mut f = facts(&[], &[]);
        f.seat_limit = 5;
        let mut missing = order_facts();
        missing.map_present = false;
        let outcome = server
            .operator_orders(&tokens(b"map nowhere"), &f, &missing)
            .expect("ours");
        assert_eq!(
            order_printed(&outcome),
            b"Can't find map maps/nowhere.bsp\n"
        );
        assert_eq!(map_file_name(b"nowhere"), b"maps/nowhere.bsp");
        // Present: the order rides the spawn request. A
        // stopped server may still order a map.
        f.running = false;
        let outcome = server
            .operator_orders(&tokens(b"spdevmap aggressor"), &f, &order_facts())
            .expect("ours");
        assert_eq!(
            outcome.effects,
            vec![OrderEffect::Spawn {
                map: b"aggressor".to_vec(),
                order: MapOrder {
                    single_player: true,
                    cheats: true,
                    kick_bots: true,
                    gametype: Some(orders::SINGLE_PLAYER),
                },
                respawn: false,
            }]
        );
        // Plain map out of single player goes back to
        // free-for-all; devmap allows cheats and kicks bots.
        let mut sp = order_facts();
        sp.gametype = orders::SINGLE_PLAYER;
        let outcome = server
            .operator_orders(&tokens(b"map aggressor"), &f, &sp)
            .expect("ours");
        assert!(matches!(
            outcome.effects[0],
            OrderEffect::Spawn {
                order: MapOrder {
                    gametype: Some(orders::FREE_FOR_ALL),
                    cheats: false,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn map_restart_decides() {
        let mut server = room();
        server.clocks_mut().map_time = 10_000;
        // A delay with warmup off only schedules.
        let outcome = orders(&mut server, b"map_restart");
        assert_eq!(
            outcome.effects,
            vec![OrderEffect::WarmupConfigstring(15_000)]
        );
        assert_eq!(server.clocks().restart_at, 15_000);
        // Already pending: silent.
        let outcome = orders(&mut server, b"map_restart 0");
        assert!(outcome.effects.is_empty());
        server.clocks_mut().restart_at = 0;
        // Zero delay restarts in place with the delay.
        let outcome = orders(&mut server, b"map_restart 0");
        assert_eq!(
            outcome.effects,
            vec![OrderEffect::RestartInPlace { delay: 0 }]
        );
        // Warmup on: the default delay restarts in place.
        let mut f = facts(&[], &[]);
        f.seat_limit = 5;
        let mut warm = order_facts();
        warm.warmup = true;
        let outcome = server
            .operator_orders(&tokens(b"map_restart"), &f, &warm)
            .expect("ours");
        assert_eq!(
            outcome.effects,
            vec![OrderEffect::RestartInPlace { delay: 5 }]
        );
        // Changed variables respawn the current map.
        let mut changed = order_facts();
        changed.changed = true;
        let outcome = server
            .operator_orders(&tokens(b"map_restart 0"), &f, &changed)
            .expect("ours");
        assert_eq!(order_printed(&outcome), b"variable change -- restarting.\n");
        assert!(matches!(
            outcome.effects[1],
            OrderEffect::Spawn { ref map, .. } if map == b"aggressor"
        ));
        // Same frame is silent even when not running;
        // not running alone prints.
        let mut same = order_facts();
        same.same_frame = true;
        f.running = false;
        let outcome = server
            .operator_orders(&tokens(b"map_restart 0"), &f, &same)
            .expect("ours");
        assert!(outcome.effects.is_empty());
        let outcome = server
            .operator_orders(&tokens(b"map_restart 0"), &f, &order_facts())
            .expect("ours");
        assert_eq!(order_printed(&outcome), b"Server is not running.\n");
    }

    #[test]
    fn order_names_are_not_the_m39a_entry() {
        let mut server = room();
        let f = facts(&[], &[]);
        for line in [
            &b"kick Ann"[..],
            b"kickall",
            b"banUser Ann",
            b"map aggressor",
            b"map_restart 0",
        ] {
            assert!(
                server.operator_command(&tokens(line), &f).is_none(),
                "{line:?} is operator_orders' name"
            );
            assert!(
                server
                    .operator_orders(&tokens(line), &f, &order_facts())
                    .is_some(),
                "{line:?} is ours"
            );
        }
        assert!(
            server
                .operator_orders(&tokens(b"status"), &f, &order_facts())
                .is_none(),
            "status stays operator_command's"
        );
    }
}
