//! The connectionless lobby: one owner for what a connectionless datagram
//! asks of the server. The flood book, the outbound bucket, the challenge
//! book and the remote console live here, and a whole datagram is answered
//! by [`Lobby::packet`]: game traffic is routed to its seat, and a
//! connectionless question is answered with the lines the console prints and
//! the action the host performs.
//!
//! The rules, as the stock server keeps them (`SV_PacketEvent`,
//! `SV_ConnectionlessPacket`, `SVC_Status`, `SVC_Info` and
//! `SVC_RemoteCommand` in `sv_main.c` are the reference):
//!
//! - game traffic is routed as [`crate::route`] says; a seat's port is taken
//!   over when it differs, and complaints about kinds without a network are
//!   printed when the traffic is dropped;
//! - a connectionless question prints the developer line `SV packet <from>
//!   : <word>` first, whatever the word, then is answered by its word;
//! - `getstatus` and `getinfo` are silent in single player, then charged to
//!   the address's bucket (10 per second) and to the outbound bucket (10 per
//!   100 ms), in that order, and answered only with a challenge of at most
//!   128 bytes;
//! - `rcon` is charged to the address's bucket, then judged by
//!   [`RemoteConsole`]: its line is printed, and its reply or its command is
//!   what the host does next;
//! - `getchallenge` is charged like the browser questions, then answered with
//!   a number; `connect` is judged against the ban list, the protocol, the
//!   reconnect limit and the challenge book; `ipAuthorize` settles a pending
//!   challenge. The authorize server is asked, not waited for, so the host
//!   carries out [`Act::Authorize`];
//! - `disconnect` is ignored, and any other word is a bad packet.

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use formats::words::Tokens;
use netcode::info;
use netcode::{Framing, Reader, TextEnd, packet};

use crate::banfile;
use crate::bans::{Address, Ban, BanVerdict, Family, is_banned, judge, lifted, nth, swept};
use crate::challenges::{Admission, Challenges, Peer, PingLimits, kind as peer_kind};
use crate::flood::{Asker, AskerFamily, Bucket, FloodBook};
use crate::listing::{self, Sitter};
use crate::orders::atoi;
use crate::rcon::{Rcon, RemoteConsole};
use crate::route::{self, Occupancy, Question, Route};
use crate::seats::{Named, by_number};

/// `MAX_MSGLEN`: the receive buffer's size, which bounds what a squeezed
/// packet decodes to.
const RECEIVE_LIMIT: usize = 16384;
/// Bytes a squeezed packet keeps as they came: the marker and `connect `.
const RAW_HEAD: usize = 12;
/// Longest text line read from a packet (`MAX_STRING_CHARS` less one).
const LINE_LIMIT: usize = 1023;
/// Requests an address may make per period (`SVC_RateLimitAddress`).
const ADDRESS_BURST: i32 = 10;
const ADDRESS_PERIOD: i32 = 1000;
/// Answers every address together may give per period (`outboundLeakyBucket`).
const OUTBOUND_BURST: i32 = 10;
const OUTBOUND_PERIOD: i32 = 100;
/// How long an address may wait on the authorize server before it is let in
/// anyway (`AUTHORIZE_TIMEOUT`).
const AUTHORIZE_TIMEOUT: i32 = 5000;

/// The server's connectionless state.
#[derive(Clone, Debug)]
pub struct Lobby {
    flood: FloodBook,
    /// C's `outboundLeakyBucket`: charged by getinfo, getstatus and
    /// getchallenge, never by rcon or connect.
    outbound: Bucket,
    challenges: Challenges,
    rcon: RemoteConsole,
    /// C's `serverBans`: the slots, and the live count. Slots past `live`
    /// keep what they held (C does not clear them), which a rehash line whose
    /// address does not read inherits (M2.4 D1).
    bans: Vec<BanSlot>,
    live: usize,
}

/// One slot of the ban list: the entry, and the text its address spells as
/// (`NET_AdrToString`; empty for an address that did not read).
#[derive(Clone, Debug)]
struct BanSlot {
    ban: Ban,
    text: Vec<u8>,
}

impl Default for Lobby {
    fn default() -> Self {
        Self::new()
    }
}

/// The clock as one packet sees it: read once, and the server's own time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// `Sys_Milliseconds()`.
    pub ms: i32,
    /// `svs.time`.
    pub server_time: i32,
}

/// A seat as the lobby needs it.
#[derive(Clone, Copy, Debug)]
pub struct Seat<'a> {
    /// The seat is not free (`state != CS_FREE`).
    pub in_use: bool,
    pub peer: Peer,
    pub qport: i32,
    /// `cl->lastConnectTime` (E3).
    pub last_connect_time: i32,
    /// What a browser sees of the seat.
    pub sitter: Sitter<'a>,
}

/// What a getchallenge needs of the authorize server (E1, E6b).
#[derive(Clone, Copy, Debug)]
pub struct Authorize<'a> {
    /// `com_standalone->integer != 0`.
    pub standalone: bool,
    /// `svs.authorizeAddress`; `None` while it is not resolved.
    pub server: Option<Peer>,
    /// `fs_game`, or the base game when empty.
    pub game: &'a [u8],
    /// `sv_strictAuth->string`.
    pub strict: &'a [u8],
}

/// Everything a packet is judged against, as plain values.
#[derive(Clone, Debug)]
pub struct Facts<'a> {
    /// `sv_maxclients` seats, in seat order.
    pub seats: &'a [Seat<'a>],
    /// What the browser answers describe (E6a).
    pub browser: listing::Facts<'a>,
    /// `Cvar_InfoString(CVAR_SERVERINFO)`.
    pub serverinfo: &'a [u8],
    /// `g_gametype == GT_SINGLE_PLAYER || ui_singlePlayerActive`.
    pub single_player: bool,
    /// `sv_rconPassword->string`.
    pub rcon_password: &'a [u8],
    /// `sv_minPing` and `sv_maxPing` (`->value`).
    pub min_ping: f32,
    pub max_ping: f32,
    /// `sv_reconnectlimit->integer` (E3).
    pub reconnect_limit: i32,
    /// `com_protocol->integer`: what `challengeResponse` carries and what
    /// `connect` is judged against. Not `browser.protocol`, which is
    /// `SVC_Info`'s value (`com_legacyprotocol` when it is above zero, so 68
    /// in the product while this is 71).
    pub protocol: i32,
    /// `com_legacyprotocol`; zero without LEGACY_PROTOCOL.
    pub legacy_protocol: i32,
    /// `NET_AdrToString(from)`, which C prints (E7).
    pub from_text: &'a [u8],
    /// `Sys_IsLANAddress(from)`, computed by the host (E6b).
    pub from_lan: bool,
    /// `None` in a STANDALONE build, where `ipAuthorize` is not a question.
    pub authorize: Option<Authorize<'a>>,
}

/// One line the console prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// `Com_DPrintf` (shown only in developer builds) rather than `Com_Printf`.
    pub developer: bool,
    /// The text, newline included.
    pub text: Vec<u8>,
}

impl Line {
    fn note(text: Vec<u8>) -> Self {
        Line {
            developer: false,
            text,
        }
    }

    fn developer(text: Vec<u8>) -> Self {
        Line {
            developer: true,
            text,
        }
    }
}

/// The console lines of one packet, in order, then the action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub console: Vec<Line>,
    pub act: Act,
}

/// What the host does once the lines are printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Nothing more.
    Drop,
    /// Game traffic for this seat; `new_port` is the port the seat takes.
    Game { seat: usize, new_port: Option<u16> },
    /// Send each payload to `to` as an out-of-band packet.
    Reply { to: Peer, oob: Vec<Vec<u8>> },
    /// What `SV_DirectConnect` continues with.
    Connect(Connect),
    /// Run `command` with output redirected to the rcon sender.
    Rcon { command: Vec<u8> },
    /// Ask the authorize server; the host does what [`Pending`] says.
    Authorize(Pending),
}

/// The client a connect packet describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connect {
    /// `argv(1)` cut as `Q_strncpyz(MAX_INFO_STRING)`, with `ip` set.
    pub userinfo: Vec<u8>,
    pub qport: i32,
    pub challenge: i32,
    /// The legacy protocol matched.
    pub compat: bool,
}

/// A getchallenge that needs the authorize server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The challenge entry the answer goes to.
    pub entry: usize,
    pub number: i32,
    /// The client's own challenge.
    pub theirs: i32,
    /// Waited longer than `AUTHORIZE_TIMEOUT` (5000 ms).
    pub timed_out: bool,
    /// `getIpAuthorize ...` for the authorize server.
    pub ask: Vec<u8>,
    /// `challengeResponse ...`, for the fallback.
    pub response: Vec<u8>,
}

/// The console line C prints for each seat a no-network sender is compared
/// with (E2).
const COMPLAINT: &[u8] = b"NET_CompareBaseAdr: bad address type\n";
/// The console line for a translated port.
const FIX_UP: &[u8] = b"SV_PacketEvent: fixing up a translated port\n";

impl Lobby {
    pub fn new() -> Self {
        Self {
            flood: FloodBook::new(),
            outbound: Bucket::default(),
            challenges: Challenges::new(),
            rcon: RemoteConsole::new(),
            bans: Vec::new(),
            live: 0,
        }
    }

    /// Answers one datagram from `from`. `received` is the bytes received and
    /// nothing more. `draw` is the server's `rand()`, which getchallenge
    /// calls twice once it has passed every gate (M2.1b).
    pub fn packet(
        &mut self,
        clock: Clock,
        from: &Peer,
        received: &[u8],
        facts: &Facts<'_>,
        draw: &mut impl FnMut() -> i32,
    ) -> Answer {
        let occupancy: Vec<Occupancy> = facts
            .seats
            .iter()
            .map(|s| Occupancy {
                in_use: s.in_use,
                peer: s.peer,
                qport: s.qport,
            })
            .collect();
        match route::route(received, from, &occupancy) {
            Route::Question => self.question(clock, from, received, facts, draw),
            Route::Seat { seat, new_port } => Answer {
                console: new_port
                    .map(|_| Line::note(FIX_UP.to_vec()))
                    .into_iter()
                    .collect(),
                act: Act::Game { seat, new_port },
            },
            Route::Nobody { complaints } => Answer {
                console: (0..complaints)
                    .map(|_| Line::note(COMPLAINT.to_vec()))
                    .collect(),
                act: Act::Drop,
            },
        }
    }

    /// `SV_ConnectionlessPacket`: the question's line, then its answer.
    fn question(
        &mut self,
        clock: Clock,
        from: &Peer,
        received: &[u8],
        facts: &Facts<'_>,
        draw: &mut impl FnMut() -> i32,
    ) -> Answer {
        let line = string_line(&decoded(received));
        let mut words = Tokens::default();
        words.split(&line, false);
        let word = words.arg(0).to_vec();

        let mut console = vec![Line::developer(join(&[
            b"SV packet ",
            facts.from_text,
            b" : ",
            &word,
            b"\n",
        ]))];
        let (more, act) = match route::question(&word, facts.authorize.is_some()) {
            Question::Status => self.browse_status(clock, from, facts, words.arg(1)),
            Question::Info => self.browse_info(clock, from, facts, words.arg(1)),
            Question::Rcon => self.remote(clock, from, facts, &words),
            Question::Bad => (
                vec![Line::developer(join(&[
                    b"bad connectionless packet from ",
                    facts.from_text,
                    b":\n",
                    &line,
                    b"\n",
                ]))],
                Act::Drop,
            ),
            Question::Challenge => self.challenge(clock, from, facts, &words, draw),
            Question::Connect => self.connect(clock, from, facts, &words),
            Question::Authorize => self.authorize_ip(clock, from, facts, &words),
            Question::Goodbye => (Vec::new(), Act::Drop),
        };
        console.extend(more);
        Answer { console, act }
    }

    /// `SV_BrowserMayAsk`: silence in single player; otherwise the address
    /// bucket, then the outbound bucket. `Err` carries what the refusal
    /// prints.
    fn may_ask(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        what: &[u8],
    ) -> Result<(), Vec<Line>> {
        if facts.single_player {
            return Err(Vec::new());
        }
        if self.flood.refuses(
            &asker(from),
            clock.ms,
            clock.ms,
            ADDRESS_BURST,
            ADDRESS_PERIOD,
        ) {
            return Err(vec![Line::developer(join(&[
                what,
                b": rate limit from ",
                facts.from_text,
                b" exceeded, dropping request\n",
            ]))]);
        }
        if self
            .outbound
            .refuses(clock.ms, OUTBOUND_BURST, OUTBOUND_PERIOD)
        {
            return Err(vec![Line::developer(join(&[
                what,
                b": rate limit exceeded, dropping request\n",
            ]))]);
        }
        Ok(())
    }

    /// `SVC_Status`.
    fn browse_status(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        challenge: &[u8],
    ) -> (Vec<Line>, Act) {
        match self.may_ask(clock, from, facts, b"SVC_Status") {
            Err(lines) => (lines, Act::Drop),
            Ok(()) => match listing::answer_getstatus(challenge, facts.serverinfo, &sitters(facts))
            {
                Some(answer) => answered(from, answer),
                None => (Vec::new(), Act::Drop),
            },
        }
    }

    /// `SVC_Info`.
    fn browse_info(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        challenge: &[u8],
    ) -> (Vec<Line>, Act) {
        match self.may_ask(clock, from, facts, b"SVC_Info") {
            Err(lines) => (lines, Act::Drop),
            Ok(()) => match listing::answer_getinfo(challenge, &facts.browser, &sitters(facts)) {
                Some(answer) => answered(from, answer),
                None => (Vec::new(), Act::Drop),
            },
        }
    }

    /// `SVC_RemoteCommand`.
    fn remote(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        words: &Tokens,
    ) -> (Vec<Line>, Act) {
        if self.flood.refuses(
            &asker(from),
            clock.ms,
            clock.ms,
            ADDRESS_BURST,
            ADDRESS_PERIOD,
        ) {
            return (
                vec![Line::developer(join(&[
                    b"SVC_RemoteCommand: rate limit from ",
                    facts.from_text,
                    b" exceeded, dropping request\n",
                ]))],
                Act::Drop,
            );
        }
        let verdict = self
            .rcon
            .judge(words.line(), words.arg(1), facts.rcon_password, clock.ms);
        let (label, act) = match verdict {
            Rcon::Dropped => {
                return (
                    vec![Line::developer(
                        b"SVC_RemoteCommand: rate limit exceeded, dropping request\n".to_vec(),
                    )],
                    Act::Drop,
                );
            }
            Rcon::Obey(command) => (
                &b"Rcon from "[..],
                Act::Rcon {
                    command: command.to_vec(),
                },
            ),
            Rcon::Unset => (
                &b"Bad rcon from "[..],
                redirect(from, b"print\nNo rconpassword set on the server.\n"),
            ),
            Rcon::Refused => (
                &b"Bad rcon from "[..],
                redirect(from, b"print\nBad rconpassword.\n"),
            ),
        };
        let printed = join(&[label, facts.from_text, b": ", &words.args_from(2), b"\n"]);
        (vec![Line::note(printed)], act)
    }

    /// Forgets a stale challenge book entry for `peer` (`SV_DropClient`).
    pub fn forget(&mut self, peer: Peer) {
        self.challenges.forget(peer);
    }

    /// Forgets the challenges, as a server shutdown does. The flood buckets
    /// survive it (E4).
    pub fn clear(&mut self) {
        self.challenges.clear();
    }

    /// Marks a challenge whose authorize server could not be reached as
    /// answered at `server_time`. `entry` is [`Pending::entry`]. The caller
    /// then sends `pending.response`. (Scaffold S2: the C seam that calls this
    /// in M2.3 only has the entry, so the argument is the entry, not the
    /// whole `Pending`.)
    pub fn authorize_unreached(&mut self, entry: usize, server_time: i32) {
        self.challenges.answered(entry, server_time);
    }
}

impl Lobby {
    /// `SV_GetChallenge` (sv_client.c, product arm): single player, the
    /// address bucket, the outbound bucket, the game-name test, then the E1
    /// draw (exactly two calls of `draw`), `Challenges::issue`, then either
    /// `Act::Authorize` or `answered` plus the `challengeResponse` reply.
    /// The game name comes from `facts.browser`; the protocol in the reply
    /// is `facts.protocol` (`com_protocol`), not `facts.browser.protocol`.
    fn challenge(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        words: &Tokens,
        draw: &mut impl FnMut() -> i32,
    ) -> (Vec<Line>, Act) {
        if let Err(lines) = self.may_ask(clock, from, facts, b"SV_GetChallenge") {
            return (lines, Act::Drop);
        }
        // `gameMismatch`: an empty name is a mismatch, unless the legacy
        // protocol is on (its game name is optional).
        let named = words.arg(2);
        let mismatch = if facts.legacy_protocol != 0 && named.is_empty() {
            false
        } else {
            named.is_empty() || named != facts.browser.gamename
        };
        if mismatch {
            let text = join(&[
                b"print\nGame mismatch: This is a ",
                facts.browser.gamename,
                b" server\n",
            ]);
            return (Vec::new(), redirect(from, &text));
        }

        // `fresh = rand() << 16; fresh ^= rand();`, in that order (E1).
        let first = draw();
        let second = draw();
        let fresh = (((first as u32) << 16) ^ (second as u32)) as i32;
        let theirs = atoi(words.arg(1));
        let issued = self
            .challenges
            .issue(*from, theirs, fresh, clock.server_time);
        let response = challenge_response(issued.number, theirs, facts.protocol);

        // The authorize server is asked about IPv4 addresses that are neither
        // LAN nor standalone. Every other challenge is answered now.
        let asks = facts
            .authorize
            .filter(|auth| from.kind == peer_kind::IP && !auth.standalone && !facts.from_lan);
        if let Some(auth) = asks {
            let [a, b, c, d, ..] = from.address;
            let ask = join(&[
                format!("getIpAuthorize {} {a}.{b}.{c}.{d} ", issued.number).as_bytes(),
                auth.game,
                b" 0 ",
                auth.strict,
            ]);
            let pending = Pending {
                entry: issued.entry,
                number: issued.number,
                theirs,
                timed_out: clock.server_time.wrapping_sub(issued.waiting_since) > AUTHORIZE_TIMEOUT,
                ask,
                response,
            };
            return (Vec::new(), Act::Authorize(pending));
        }

        self.challenges.answered(issued.entry, clock.server_time);
        (Vec::new(), redirect(from, &response))
    }

    /// `SV_AuthorizeIpPacket` (sv_client.c, product arm): the sender must be
    /// the authorize server by base address, then `Challenges::authorized`
    /// and the demo/accept/unknown/failed replies to the ticket's peer.
    fn authorize_ip(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        words: &Tokens,
    ) -> (Vec<Line>, Act) {
        // No authorize server (NA_BAD) is never the sender either.
        let from_server = facts
            .authorize
            .and_then(|auth| auth.server)
            .is_some_and(|server| same_base(from, &server));
        if !from_server {
            return (
                vec![Line::note(
                    b"SV_AuthorizeIpPacket: not from authorize server\n".to_vec(),
                )],
                Act::Drop,
            );
        }

        let number = atoi(words.arg(1));
        let verdict = words.arg(2);
        let reason = words.arg(3);
        let accept = verdict.eq_ignore_ascii_case(b"accept");
        // Any reply but accept clears the entry, so it never times out.
        let Some(ticket) = self
            .challenges
            .authorized(number, clock.server_time, accept)
        else {
            return (
                vec![Line::note(
                    b"SV_AuthorizeIpPacket: challenge not found\n".to_vec(),
                )],
                Act::Drop,
            );
        };

        let payload = if verdict.eq_ignore_ascii_case(b"demo") {
            b"print\nServer is not a demo server\n".to_vec()
        } else if accept {
            challenge_response(number, ticket.theirs, facts.protocol)
        } else {
            // `Cmd_Argv` gives "" for an absent word, which is never NULL, so
            // the stock "no reason" wording is unreachable: the reason is
            // printed as it is, empty or not.
            join(&[b"print\n", reason, b"\n"])
        };
        (Vec::new(), redirect(&ticket.peer, &payload))
    }

    /// `SV_DirectConnect` up to `newcl = &temp` (sv_client.c, product arm):
    /// `SVC_DirectConnect ()`, the ban test, the protocol test (against
    /// `facts.protocol`, or `facts.legacy_protocol` for `compat`), the E3 quick
    /// reject, `ip`, the userinfo length test, `Info_SetValueForKey`, and
    /// `Challenges::admit` unless the peer is loopback. Seat choice is M3.2.
    fn connect(
        &mut self,
        clock: Clock,
        from: &Peer,
        facts: &Facts<'_>,
        words: &Tokens,
    ) -> (Vec<Line>, Act) {
        let mut console = vec![Line::developer(b"SVC_DirectConnect ()\n".to_vec())];

        if is_banned(&self.live_bans(), &ban_address(from)) {
            let text = b"print\nYou are banned from this server.\n";
            return (console, redirect(from, text));
        }

        // `Q_strncpyz(userinfo, Cmd_Argv(1), MAX_INFO_STRING)`: one byte short.
        let argument = words.arg(1);
        let mut userinfo = argument[..argument.len().min(info::LIMIT - 1)].to_vec();

        let version = atoi(info::value(&userinfo, b"protocol"));
        let compat = version > 0 && version == facts.legacy_protocol;
        if !compat && version != facts.protocol {
            console.push(Line::developer(
                format!("    rejected connect from version {version}\n").into_bytes(),
            ));
            let text = format!(
                "print\nServer uses protocol version {} (yours is {version}).\n",
                facts.protocol
            );
            return (console, redirect(from, text.as_bytes()));
        }

        let challenge = atoi(info::value(&userinfo, b"challenge"));
        let qport = atoi(info::value(&userinfo, b"qport"));

        // E3, the quick reject. Each in-use seat is compared in turn, and a
        // comparison of a kind with no network prints its complaint (E2).
        for seat in facts.seats.iter().filter(|s| s.in_use) {
            if seat.peer.kind == from.kind && !has_network(from.kind) {
                console.push(Line::note(COMPLAINT.to_vec()));
            }
            if same_base(from, &seat.peer) && (seat.qport == qport || from.port == seat.peer.port) {
                let limit = facts.reconnect_limit.wrapping_mul(1000);
                if clock.server_time.wrapping_sub(seat.last_connect_time) < limit {
                    console.push(Line::developer(join(&[
                        facts.from_text,
                        b":reconnect rejected : too soon\n",
                    ])));
                    return (console, Act::Drop);
                }
                break;
            }
        }

        // `NET_IsLocalAddress`: loopback is `localhost`, anything else its text.
        let is_local = from.kind == peer_kind::LOOPBACK;
        let ip: &[u8] = if is_local {
            b"localhost"
        } else {
            facts.from_text
        };
        if ip.len() + userinfo.len() + 4 >= info::LIMIT {
            let text = b"print\nUserinfo string length exceeded.  Try removing setu cvars from your config.\n";
            return (console, redirect(from, text));
        }
        if let Err(refused) = info::set(&mut userinfo, b"ip", ip) {
            console.push(Line::note(refusal(refused, ip)));
        }

        // Loopback clients need no challenge; everyone else must hold one.
        if !is_local {
            let limits = PingLimits {
                lan: facts.from_lan,
                min: facts.min_ping,
                max: facts.max_ping,
            };
            match self
                .challenges
                .admit(*from, challenge, clock.server_time, limits)
            {
                Admission::Unknown => {
                    let text = b"print\nNo or bad challenge for your address.\n";
                    return (console, redirect(from, text));
                }
                // Turned away without a word, so the server's messages stay up.
                Admission::Refused => return (console, Act::Drop),
                Admission::TooLow(entry, _) => {
                    console.push(Line::developer(
                        format!("Client {entry} rejected on a too low ping\n").into_bytes(),
                    ));
                    let text = b"print\nServer is for high pings only\n";
                    return (console, redirect(from, text));
                }
                Admission::TooHigh(entry, _) => {
                    console.push(Line::developer(
                        format!("Client {entry} rejected on a too high ping\n").into_bytes(),
                    ));
                    let text = b"print\nServer is for low pings only\n";
                    return (console, redirect(from, text));
                }
                Admission::Admitted(entry, ping) => {
                    console.push(Line::note(
                        format!("Client {entry} connecting with {ping} challenge ping\n")
                            .into_bytes(),
                    ));
                }
            }
        }

        (
            console,
            Act::Connect(Connect {
                userinfo,
                qport,
                challenge,
                compat,
            }),
        )
    }
}

/// The address a ban is judged against (`SV_BanRecord` in the product
/// arm): loopback, IPv4 and IPv6 keep their bytes; every other kind is
/// `Family::Other`, which no ban covers. M2.1b (connect) and M2.4 (the
/// clientnum form of `banaddr`) use it.
fn ban_address(peer: &Peer) -> Address {
    let (family, width) = match peer.kind {
        peer_kind::LOOPBACK => (Family::Loopback, 0),
        peer_kind::IP => (Family::V4, 4),
        peer_kind::IP6 => (Family::V6, 16),
        _ => {
            return Address {
                family: Family::Other,
                bytes: [0; 16],
            };
        }
    };
    let mut bytes = [0; 16];
    bytes[..width].copy_from_slice(&peer.address[..width]);
    Address { family, bytes }
}

/// `NET_CompareBaseAdr`: the same address, the port aside. A kind with no
/// network never matches.
fn same_base(a: &Peer, b: &Peer) -> bool {
    a.kind == b.kind
        && match a.kind {
            peer_kind::LOOPBACK => true,
            peer_kind::IP => a.address[..4] == b.address[..4],
            peer_kind::IP6 => a.address == b.address,
            _ => false,
        }
}

/// Whether an address of this kind has a network (loopback, IPv4, IPv6).
fn has_network(kind: u8) -> bool {
    matches!(kind, peer_kind::LOOPBACK | peer_kind::IP | peer_kind::IP6)
}

/// `challengeResponse <number> <theirs> <protocol>`.
fn challenge_response(number: i32, theirs: i32, protocol: i32) -> Vec<u8> {
    format!("challengeResponse {number} {theirs} {protocol}").into_bytes()
}

/// The console line for an info string value that was not set (`Info_SetValueForKey`).
fn refusal(refused: info::Refused, value: &[u8]) -> Vec<u8> {
    match refused {
        info::Refused::Forbidden(c) => join(&[
            b"^3Can't use keys or values with a '",
            &[c],
            b"': ip = ",
            value,
            b"\n",
        ]),
        info::Refused::TooLong => b"Info string length exceeded\n".to_vec(),
    }
}

// ---------------------------------------------------------------------------
// M2.4 scaffold: the ban list moves into `Lobby`. M2.4a adds the private
// field (see `Lobby::bans`); M2.4b removes `Facts::bans` and points the
// connect ban test at the owned list (plan M2.4, D1–D3). Signatures are
// binding; escalate interface defects (§2.4).
// ---------------------------------------------------------------------------

/// Most entries the ban list holds (`SERVER_MAXBANS`).
pub const BAN_LIMIT: usize = 1024;

/// An operator ban command (`sv_ccmds.c`), by the handler that runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BanOrder {
    /// `rehashbans`: `SV_RehashBans_f`. Answers [`BanFile::Read`] when a ban
    /// file is set; the host then calls [`Lobby::read_bans`].
    Rehash,
    /// `listbans`: `SV_ListBans_f`.
    List,
    /// `banaddr` (`exception: false`) or `exceptaddr` (`true`):
    /// `SV_AddBanToList`.
    Add { exception: bool },
    /// `bandel` (`false`) or `exceptdel` (`true`): `SV_DelBanFromList`.
    Delete { exception: bool },
    /// `flushbans`: `SV_FlushBans_f`.
    Flush,
}

/// An address as the host read it and spells it (E7): `NET_StringToAdr`
/// gives `address`, `NET_AdrToString` gives `text`. Rust never parses or
/// formats an address itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spelled {
    pub address: Address,
    pub text: Vec<u8>,
}

/// A seat as `banaddr <clientnum>` sees it (`SV_GetPlayerByNum`, then
/// `cl->netchan.remoteAddress`).
#[derive(Clone, Copy, Debug)]
pub struct BanSeat<'a> {
    /// `cl->state != CS_FREE`.
    pub in_use: bool,
    /// The seat's address; `Family::Other` for a bot.
    pub address: Address,
    /// `NET_AdrToString(cl->netchan.remoteAddress)`.
    pub text: &'a [u8],
}

/// What a ban command is judged against, as plain values.
#[derive(Clone, Copy, Debug)]
pub struct BanFacts<'a> {
    /// `com_sv_running->integer != 0`.
    pub running: bool,
    /// `sv_banFile->string` is not empty.
    pub ban_file: bool,
    /// `sv_maxclients` seats, in seat order.
    pub seats: &'a [BanSeat<'a>],
}

/// What the host does with the ban file after a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BanFile {
    /// Read `<game dir>/<sv_banFile>` and hand its bytes to
    /// [`Lobby::read_bans`] (only when it opens).
    Read,
    /// Write this text over the ban file (`SV_WriteBans`).
    Write(Vec<u8>),
}

/// The console lines of one ban command, in order, then the file request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bans {
    pub console: Vec<Line>,
    pub file: Option<BanFile>,
}

impl Lobby {
    /// Runs one operator ban command. `argv` is `Cmd_Argv(0..Cmd_Argc())`.
    /// `resolve` is the host's `NET_StringToAdr(text, NA_UNSPEC)` plus
    /// `NET_AdrToString`; it is called only where C calls `NET_StringToAdr`
    /// (`SV_ParseCIDRNotation`), and may print (its lines come before this
    /// command's, which is where C prints them too).
    ///
    /// M2.4a adds the private field this works on. C's `serverBans` array
    /// keeps stale slots past `serverBansCount` (a rehash line whose address
    /// does not read keeps the old slot's exception flag and subnet), so the
    /// field keeps slots and a live count, not just a `Vec` of live entries.
    ///
    /// `Rehash` has no running check (`SV_RehashBans_f` never reads
    /// `com_sv_running`); every other order refuses (D2).
    pub fn bans(
        &mut self,
        order: BanOrder,
        argv: &[&[u8]],
        facts: &BanFacts<'_>,
        resolve: &mut impl FnMut(&[u8]) -> Option<Spelled>,
    ) -> Bans {
        let mut console = Vec::new();
        match order {
            BanOrder::Rehash => {
                // SV_RehashBans_f clears the list first and never reads the
                // server's running state (D2).
                self.live = 0;
                let file = facts.ban_file.then_some(BanFile::Read);
                return Bans { console, file };
            }
            _ if !facts.running => {
                console.push(Line::note(b"Server is not running.\n".to_vec()));
                return Bans {
                    console,
                    file: None,
                };
            }
            BanOrder::List => {
                let entries: Vec<(bool, &[u8], i32)> = self.bans[..self.live]
                    .iter()
                    .map(|slot| (slot.ban.exception, slot.text.as_slice(), slot.ban.subnet))
                    .collect();
                console.extend(banfile::listing(&entries).into_iter().map(Line::note));
                return Bans {
                    console,
                    file: None,
                };
            }
            _ => {}
        }
        // Whether the command reached SV_WriteBans.
        let wrote = match order {
            BanOrder::Flush => {
                self.live = 0;
                console.push(Line::note(
                    b"All bans and exceptions have been deleted.\n".to_vec(),
                ));
                true
            }
            BanOrder::Add { exception } => self.add(exception, argv, facts, resolve, &mut console),
            BanOrder::Delete { exception } => self.delete(exception, argv, resolve, &mut console),
            BanOrder::Rehash | BanOrder::List => false,
        };
        let file = (wrote && facts.ban_file).then(|| BanFile::Write(self.file_text()));
        Bans { console, file }
    }

    /// The second half of `rehashbans`: the ban file's bytes, as
    /// `FS_Read` gave them. Prints nothing (`SV_RehashBans_f` does not).
    ///
    /// A line whose address does not read (`resolve` gives `None`) still
    /// fills its slot and counts: C's `NET_StringToAdr` makes the address
    /// `NA_BAD`, here `Family::Other`, which never matches a connect. The
    /// slot keeps its old exception flag and subnet. C spells an `NA_BAD`
    /// address with whatever `NET_AdrToString`'s static buffer last held;
    /// Rust spells it as the empty string in `listbans`, the saved file and
    /// `bandel`'s "Deleting" line (M2.4 D1, an accepted divergence).
    pub fn read_bans(&mut self, text: &[u8], resolve: &mut impl FnMut(&[u8]) -> Option<Spelled>) {
        // SV_RehashBans_f's loop: a line whose address reads takes the slot
        // and repairs its subnet by family; one that does not keeps the
        // slot's exception flag and subnet (zero if never written) with an
        // address that is NA_BAD, which never matches and spells as "".
        let saved = banfile::read_saved_bans(text);
        for (index, line) in saved.iter().enumerate() {
            // The resolver is C's NET_StringToAdr, which reads a C string: the
            // address ends at a NUL byte inside it (SV_RehashBans_f's string).
            let address = &text[line.address.clone()];
            let address = address.split(|&b| b == 0).next().unwrap_or(address);
            let slot = match resolve(address) {
                Some(spelled) => BanSlot {
                    ban: Ban {
                        address: spelled.address,
                        subnet: banfile::saved_subnet(spelled.address.family, line.subnet),
                        exception: line.exception,
                    },
                    text: spelled.text,
                },
                None => {
                    let (exception, subnet) = self
                        .bans
                        .get(index)
                        .map_or((false, 0), |old| (old.ban.exception, old.ban.subnet));
                    BanSlot {
                        ban: Ban {
                            address: Address {
                                family: Family::Other,
                                bytes: [0; 16],
                            },
                            subnet,
                            exception,
                        },
                        text: Vec::new(),
                    }
                }
            };
            self.store(index, slot);
        }
        self.live = saved.len();
    }
}

/// The ban commands' steps, each as its C function runs them.
impl Lobby {
    /// `SV_AddBanToList`. Returns whether it reached `SV_WriteBans`.
    fn add(
        &mut self,
        exception: bool,
        argv: &[&[u8]],
        facts: &BanFacts<'_>,
        resolve: &mut impl FnMut(&[u8]) -> Option<Spelled>,
        console: &mut Vec<Line>,
    ) -> bool {
        let name = argv.first().copied().unwrap_or(b"");
        if !(2..=3).contains(&argv.len()) {
            console.push(Line::note(join(&[
                b"Usage: ",
                name,
                b" (ip[/subnet] | clientnum [subnet])\n",
            ])));
            return false;
        }
        if self.live >= BAN_LIMIT {
            console.push(Line::note(
                b"Error: Maximum number of bans/exceptions exceeded.\n".to_vec(),
            ));
            return false;
        }
        let banstring = argv[1];
        let (spelled, mask) = if is_address(banstring) {
            match parse_cidr(banstring, resolve, console) {
                Some(found) => found,
                None => return false,
            }
        } else {
            let Some(seat) = seat_by_number(argv[1], facts, console) else {
                console.push(Line::note(join(&[
                    b"Error: Playernum ",
                    banstring,
                    b" does not exist.\n",
                ])));
                return false;
            };
            let mask = match (argv.get(2), seat.address.family) {
                (Some(text), Family::V4) => clamp(atoi(text), 1..=32, 32),
                (Some(text), _) => clamp(atoi(text), 1..=128, 128),
                (None, Family::V6) => 128,
                (None, _) => 32,
            };
            (
                Spelled {
                    address: seat.address,
                    text: seat.text.to_vec(),
                },
                mask,
            )
        };
        if !matches!(spelled.address.family, Family::V4 | Family::V6) {
            console.push(Line::note(
                b"Error: Can ban players connected via the internet only.\n".to_vec(),
            ));
            return false;
        }

        let new = Ban {
            address: spelled.address,
            subnet: mask,
            exception,
        };
        let text = spelled.text;
        let kind =
            |exception: bool| -> &'static [u8] { if exception { b"exception" } else { b"ban" } };
        let title =
            |exception: bool| -> &'static [u8] { if exception { b"Exception" } else { b"Ban" } };
        match judge(&self.live_bans(), &new) {
            BanVerdict::Covered(at) => {
                let old = &self.bans[at];
                console.push(Line::note(join(&[
                    b"Error: ",
                    title(old.ban.exception),
                    b" ",
                    &old.text,
                    b"/",
                    &num(old.ban.subnet),
                    b" supersedes ",
                    kind(exception),
                    b" ",
                    &text,
                    b"/",
                    &num(mask),
                    b"\n",
                ])));
                return false;
            }
            BanVerdict::Covers(at) => {
                let old = &self.bans[at];
                console.push(Line::note(join(&[
                    b"Error: ",
                    title(exception),
                    b" ",
                    &text,
                    b"/",
                    &num(mask),
                    b" supersedes already existing ",
                    kind(old.ban.exception),
                    b" ",
                    &old.text,
                    b"/",
                    &num(old.ban.subnet),
                    b"\n",
                ])));
                return false;
            }
            BanVerdict::Accepted => {}
        }

        // The superseded entries go, in order, as the reference's while loop
        // removes them (not the product arm's reverse loop: the slots past the
        // count are C's, and they are what a later rehash inherits).
        let mut index = 0;
        while index < self.live {
            if swept(&self.bans[index].ban, &new) {
                self.remove(index);
            } else {
                index += 1;
            }
        }
        self.store(
            self.live,
            BanSlot {
                ban: new,
                text: text.clone(),
            },
        );
        self.live += 1;
        // "Added %s: %s/%d" with `ban exception` or `ban`
        let added: &[u8] = if exception { b"ban exception" } else { b"ban" };
        console.push(Line::note(join(&[
            b"Added ",
            added,
            b": ",
            &text,
            b"/",
            &num(mask),
            b"\n",
        ])));
        true
    }

    /// `SV_DelBanFromList`. Returns whether it reached `SV_WriteBans`.
    fn delete(
        &mut self,
        exception: bool,
        argv: &[&[u8]],
        resolve: &mut impl FnMut(&[u8]) -> Option<Spelled>,
        console: &mut Vec<Line>,
    ) -> bool {
        let name = argv.first().copied().unwrap_or(b"");
        if argv.len() != 2 {
            console.push(Line::note(join(&[
                b"Usage: ",
                name,
                b" (ip[/subnet] | num)\n",
            ])));
            return false;
        }
        let banstring = argv[1];
        let kind: &[u8] = if exception { b"exception" } else { b"ban" };
        if is_address(banstring) {
            let Some((spelled, mask)) = parse_cidr(banstring, resolve, console) else {
                return false;
            };
            let mut index = 0;
            while index < self.live {
                let old = self.bans[index].ban;
                if lifted(&old, &spelled.address, mask, exception) {
                    console.push(Line::note(join(&[
                        b"Deleting ",
                        kind,
                        b" ",
                        &self.bans[index].text,
                        b"/",
                        &num(old.subnet),
                        b"\n",
                    ])));
                    self.remove(index);
                } else {
                    index += 1;
                }
            }
        } else {
            let todel = atoi(banstring);
            if todel < 1 || todel > self.live as i32 {
                console.push(Line::note(b"Error: Invalid ban number given\n".to_vec()));
                return false;
            }
            if let Some(index) = nth(&self.live_bans(), exception, todel) {
                console.push(Line::note(join(&[
                    b"Deleting ",
                    kind,
                    b" ",
                    &self.bans[index].text,
                    b"/",
                    &num(self.bans[index].ban.subnet),
                    b"\n",
                ])));
                self.remove(index);
            }
        }
        true
    }

    /// The entries in use, in order.
    fn live_bans(&self) -> Vec<Ban> {
        self.bans[..self.live].iter().map(|slot| slot.ban).collect()
    }

    /// `SV_WriteBans`: one saved line per entry in use.
    fn file_text(&self) -> Vec<u8> {
        self.bans[..self.live]
            .iter()
            .flat_map(|slot| {
                banfile::write_saved_ban(i32::from(slot.ban.exception), &slot.text, slot.ban.subnet)
            })
            .collect()
    }

    /// Writes slot `index`, which is the next one past the list or inside it.
    fn store(&mut self, index: usize, slot: BanSlot) {
        if index < self.bans.len() {
            self.bans[index] = slot;
        } else {
            self.bans.push(slot);
        }
    }

    /// `SV_DelBanEntryFromList`: the entries after `index` move down over it
    /// (memmove), so the slot past the count keeps its old contents.
    fn remove(&mut self, index: usize) {
        let last = self.live - 1;
        if index < last {
            self.bans[index..=last].rotate_left(1);
            // The rotation put the old last entry one slot down; memmove
            // leaves the last slot holding it.
            self.bans[last] = self.bans[last - 1].clone();
        }
        self.live = last;
    }
}

/// Whether a ban command's argument is an address rather than a number
/// (`strchr(banstring, '.') || strchr(banstring, ':')`).
fn is_address(text: &[u8]) -> bool {
    text.iter().any(|&c| c == b'.' || c == b':')
}

/// `SV_ParseCIDRNotation`: the text before the first `/` is resolved (and
/// printed with `Error: Invalid address` when it does not resolve, which
/// cuts it there, D note); the subnet is `atoi` of the rest, repaired by
/// the address's family.
fn parse_cidr(
    text: &[u8],
    resolve: &mut impl FnMut(&[u8]) -> Option<Spelled>,
    console: &mut Vec<Line>,
) -> Option<(Spelled, i32)> {
    let (head, suffix) = match text.iter().position(|&c| c == b'/') {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let Some(spelled) = resolve(head) else {
        console.push(Line::note(join(&[b"Error: Invalid address ", head, b"\n"])));
        return None;
    };
    let mask = match (suffix, spelled.address.family) {
        (Some(rest), Family::V4) => clamp(atoi(rest), 1..=32, 32),
        (Some(rest), _) => clamp(atoi(rest), 1..=128, 128),
        (None, Family::V4) => 32,
        (None, _) => 128,
    };
    Some((spelled, mask))
}

/// The seat a `clientnum` names (`SV_GetPlayerByNum`, the reference arm's
/// messages), or `None` after printing why.
fn seat_by_number<'s, 'a>(
    text: &[u8],
    facts: &'s BanFacts<'a>,
    console: &mut Vec<Line>,
) -> Option<&'s BanSeat<'a>> {
    let occupied: Vec<bool> = facts.seats.iter().map(|seat| seat.in_use).collect();
    match by_number(text, &occupied) {
        Named::Taken(seat) => Some(&facts.seats[seat]),
        Named::NotANumber => {
            console.push(Line::note(join(&[b"Bad slot number: ", text, b"\n"])));
            None
        }
        Named::OutOfRange(number) => {
            console.push(Line::note(join(&[
                b"Bad client slot: ",
                &num(number),
                b"\n",
            ])));
            None
        }
        Named::Empty(number) => {
            console.push(Line::note(join(&[
                b"Client ",
                &num(number),
                b" is not active\n",
            ])));
            None
        }
    }
}

/// `value` if it is in `range`, else `fallback`.
fn clamp(value: i32, range: core::ops::RangeInclusive<i32>, fallback: i32) -> i32 {
    if range.contains(&value) {
        value
    } else {
        fallback
    }
}

/// A number as the console prints it (`%d`).
fn num(value: i32) -> Vec<u8> {
    format!("{value}").into_bytes()
}

/// The answer a browser request is given: its console notes, then the reply.
fn answered(to: &Peer, answer: listing::Answer) -> (Vec<Line>, Act) {
    let console = answer
        .notes
        .split_inclusive(|&c| c == b'\n')
        .map(|line| Line::note(line.to_vec()))
        .collect();
    (console, redirect_to(to, answer.text))
}

/// A reply of one out-of-band payload to `to`.
fn redirect(to: &Peer, payload: &[u8]) -> Act {
    redirect_to(to, payload.to_vec())
}

fn redirect_to(to: &Peer, payload: Vec<u8>) -> Act {
    Act::Reply {
        to: *to,
        oob: vec![payload],
    }
}

/// The address a flood bucket is kept for (`SVC_BucketForAddress`): IPv4 and
/// IPv6 askers are found again by their address; a failed lookup is never
/// filed; loopback, bots and broadcast each take a bucket of their own.
fn asker(peer: &Peer) -> Asker {
    let family = match peer.kind {
        0 => AskerFamily::Unknown,
        peer_kind::IP => AskerFamily::V4,
        peer_kind::IP6 => AskerFamily::V6,
        _ => AskerFamily::Unnamed,
    };
    let mut v4 = [0; 4];
    v4.copy_from_slice(&peer.address[..4]);
    Asker {
        family,
        v4,
        v6: peer.address,
    }
}

fn sitters<'a>(facts: &Facts<'a>) -> Vec<Sitter<'a>> {
    facts.seats.iter().map(|s| s.sitter).collect()
}

/// The datagram as the stock server reads it: a squeezed `connect` is
/// decompressed past its first twelve bytes (`Huff_Decompress(msg, 12)`).
/// Nothing shorter than thirteen bytes is ever decompressed, so the bytes
/// past a short datagram never take part (E5).
fn decoded(received: &[u8]) -> Vec<u8> {
    if received.len() > RAW_HEAD && route::squeezed(received) {
        let mut text = received[..RAW_HEAD].to_vec();
        text.extend(packet::unpack(
            &received[RAW_HEAD..],
            RECEIVE_LIMIT - RAW_HEAD,
        ));
        text
    } else {
        received.to_vec()
    }
}

/// `MSG_ReadStringLine` after the marker: text up to a newline, a zero or the
/// end, at most 1023 bytes, with `%` and bytes above 127 made `.`.
fn string_line(text: &[u8]) -> Vec<u8> {
    let mut reader = Reader {
        data: text,
        framing: Framing::Plain,
        bit: 0,
        position: 0,
    };
    let _ = reader.long();
    reader.text(TextEnd::Newline).take(LINE_LIMIT).collect()
}

/// Concatenates byte strings.
fn join(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    const CLOCK: i32 = 1000;

    fn peer(last: u8, port: u16) -> Peer {
        let mut address = [0; 16];
        address[..4].copy_from_slice(&[10, 0, 0, last]);
        Peer {
            kind: peer_kind::IP,
            address,
            port,
            scope: 0,
        }
    }

    /// The peer whose text `facts` gives.
    fn me() -> Peer {
        peer(5, 4000)
    }

    /// Puts `me()`'s address on the owned ban list (an exception when asked).
    fn ban_me(lobby: &mut Lobby, exception: bool) {
        let line = format!("{} 10.0.0.5 32\n", u8::from(exception));
        lobby.read_bans(line.as_bytes(), &mut |text| {
            (text == b"10.0.0.5").then(|| Spelled {
                address: ban_address(&me()),
                text: text.to_vec(),
            })
        });
    }

    fn bot() -> Peer {
        Peer {
            kind: 1,
            ..Peer::default()
        }
    }

    fn seat(peer: Peer, qport: i32) -> Seat<'static> {
        Seat {
            in_use: true,
            peer,
            qport,
            last_connect_time: 0,
            sitter: Sitter::default(),
        }
    }

    fn facts<'a>(seats: &'a [Seat<'a>]) -> Facts<'a> {
        Facts {
            seats,
            browser: listing::Facts {
                gamename: b"Quake3Arena",
                protocol: 71,
                hostname: b"noname",
                mapname: b"aggressor",
                private_seats: 0,
                gametype: 0,
                pure: 1,
                needpass: 0,
                voice: b"",
                min_ping: 0,
                max_ping: 0,
                game: b"",
            },
            serverinfo: b"\\sv_hostname\\noname",
            single_player: false,
            rcon_password: b"",
            min_ping: 0.0,
            max_ping: 0.0,
            reconnect_limit: 0,
            protocol: 71,
            legacy_protocol: 0,
            from_text: b"10.0.0.5:4000",
            from_lan: false,
            authorize: None,
        }
    }

    /// A datagram: the marker and `text`.
    fn oob(text: &[u8]) -> Vec<u8> {
        [&[0xff; 4][..], text].concat()
    }

    fn send(lobby: &mut Lobby, ms: i32, from: &Peer, datagram: &[u8], facts: &Facts<'_>) -> Answer {
        lobby.packet(
            Clock {
                ms,
                server_time: ms,
            },
            from,
            datagram,
            facts,
            &mut || 0,
        )
    }

    fn dev(text: &[u8]) -> Line {
        Line {
            developer: true,
            text: text.to_vec(),
        }
    }

    fn note(text: &[u8]) -> Line {
        Line {
            developer: false,
            text: text.to_vec(),
        }
    }

    /// What a host must be able to hold: C's arena and span array
    /// (`IDT3_LOBBY_ARENA`, `IDT3_LOBBY_SPANS` in `engine/code/server/server.h`),
    /// every text NUL-terminated and one span apiece (`binder/src/lobby.rs`).
    const HOST_ARENA: usize = 32768;
    const HOST_SPANS: usize = 256;

    fn host_cost(answer: &Answer) -> (usize, usize) {
        let mut texts: Vec<&[u8]> = answer.console.iter().map(|l| &l.text[..]).collect();
        match &answer.act {
            Act::Reply { oob, .. } => texts.extend(oob.iter().map(|p| &p[..])),
            Act::Connect(c) => texts.push(&c.userinfo),
            Act::Rcon { command } => texts.push(command),
            Act::Authorize(p) => {
                texts.push(&p.ask);
                texts.push(&p.response);
            }
            Act::Drop | Act::Game { .. } => {}
        }
        (texts.iter().map(|t| t.len() + 1).sum(), texts.len())
    }

    /// S4: the binder returns `TOO_SMALL` when an answer does not fit, so
    /// the storage C owns has to be above the largest answer there can be:
    /// a full `getstatus`, a datagram every seat complains about, and the
    /// longest connect.
    #[test]
    fn largest_answer_fits_the_host_storage() {
        let names = [[b'n'; 31]; 64];
        let sitters: Vec<Seat<'_>> = names
            .iter()
            .map(|name| Seat {
                in_use: true,
                peer: bot(),
                qport: 1,
                last_connect_time: 0,
                sitter: Sitter {
                    present: true,
                    bot: false,
                    score: i32::MIN,
                    ping: 999,
                    name,
                },
            })
            .collect();
        let long_info = [&b"\\"[..], &[b'k'; 500], b"\\", &[b'v'; 500]].concat();
        let mut f = facts(&sitters);
        f.serverinfo = &long_info;
        let from = bot();
        let mut lobby = Lobby::new();

        let status = send(
            &mut lobby,
            0,
            &from,
            &oob(&[&b"getstatus "[..], &[b'c'; 128]].concat()),
            &f,
        );
        let (bytes, spans) = host_cost(&status);
        assert!(matches!(status.act, Act::Reply { .. }));
        assert!(
            bytes <= HOST_ARENA && spans <= HOST_SPANS,
            "{bytes} {spans}"
        );

        // 64 in-use seats of the sender's own network-less kind: one
        // complaint apiece, with game traffic and with a connect.
        let game = send(&mut lobby, 1, &from, &[0, 0, 0, 1, 0, 0], &f);
        let (bytes, spans) = host_cost(&game);
        assert_eq!(game.console.len(), 64);
        assert!(
            bytes <= HOST_ARENA && spans <= HOST_SPANS,
            "{bytes} {spans}"
        );

        let info = [
            &b"\\protocol\\71\\challenge\\1\\qport\\1\\"[..],
            &[b'k'; 900],
            b"\\v\\1",
        ]
        .concat();
        let connect = send(
            &mut lobby,
            2,
            &from,
            &oob(&[&b"connect \""[..], &info, b"\""].concat()),
            &f,
        );
        let (bytes, spans) = host_cost(&connect);
        assert!(
            bytes <= HOST_ARENA && spans <= HOST_SPANS,
            "{bytes} {spans}"
        );
    }

    fn sv_packet(word: &[u8]) -> Line {
        dev(&[&b"SV packet 10.0.0.5:4000 : "[..], word, b"\n"].concat())
    }

    fn reply(to: Peer, payload: &[u8]) -> Act {
        Act::Reply {
            to,
            oob: vec![payload.to_vec()],
        }
    }

    #[test]
    fn game_traffic_goes_to_its_seat_and_a_translated_port_is_taken() {
        let mut lobby = Lobby::new();
        let seats = [seat(me(), 7), seat(me(), 8)];
        let f = facts(&seats);
        let moved = peer(5, 4001);
        let answer = send(&mut lobby, CLOCK, &moved, &[1, 0, 0, 0, 8, 0, 9, 9], &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![note(b"SV_PacketEvent: fixing up a translated port\n")],
                act: Act::Game {
                    seat: 1,
                    new_port: Some(4001),
                },
            }
        );
        let same = send(&mut lobby, CLOCK, &me(), &[1, 0, 0, 0, 7, 0], &f);
        assert_eq!(
            same,
            Answer {
                console: vec![],
                act: Act::Game {
                    seat: 0,
                    new_port: None,
                },
            }
        );
    }

    #[test]
    fn unclaimed_game_traffic_is_dropped_quietly_and_a_truncated_one_is_too() {
        let mut lobby = Lobby::new();
        let seats = [seat(me(), 7)];
        let f = facts(&seats);
        let nobody = send(&mut lobby, CLOCK, &me(), &[1, 0, 0, 0, 9, 0], &f);
        assert_eq!(
            nobody,
            Answer {
                console: vec![],
                act: Act::Drop
            }
        );
        let short = send(&mut lobby, CLOCK, &me(), &[1, 2, 3], &f);
        assert_eq!(
            short,
            Answer {
                console: vec![],
                act: Act::Drop
            }
        );
    }

    #[test]
    fn bot_sender_complains_once_per_bot_seat_and_is_dropped() {
        let mut lobby = Lobby::new();
        let seats = [seat(bot(), 0xffff), seat(me(), 1), seat(bot(), 0xffff)];
        let f = facts(&seats);
        let answer = send(&mut lobby, CLOCK, &bot(), &[1, 2, 3, 4, 5, 6], &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![
                    note(b"NET_CompareBaseAdr: bad address type\n"),
                    note(b"NET_CompareBaseAdr: bad address type\n"),
                ],
                act: Act::Drop,
            }
        );
    }

    #[test]
    fn unknown_word_and_empty_question_print_their_lines_and_drop() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let unknown = send(&mut lobby, CLOCK, &me(), &oob(b"foo bar"), &f);
        assert_eq!(
            unknown,
            Answer {
                console: vec![
                    sv_packet(b"foo"),
                    dev(b"bad connectionless packet from 10.0.0.5:4000:\nfoo bar\n"),
                ],
                act: Act::Drop,
            }
        );
        let empty = send(&mut lobby, CLOCK, &me(), &[0xff; 4], &f);
        assert_eq!(
            empty.console,
            vec![
                sv_packet(b""),
                dev(b"bad connectionless packet from 10.0.0.5:4000:\n\n"),
            ]
        );
    }

    #[test]
    fn bad_words_are_made_printable_and_cut_at_the_newline() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"o%o\xe9x\nrest"), &f);
        assert_eq!(
            answer.console[1],
            dev(b"bad connectionless packet from 10.0.0.5:4000:\no.o.x\n")
        );
    }

    #[test]
    fn a_long_bad_line_is_cut_to_1023_bytes() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let mut text = b"x".repeat(2000);
        text.push(b'\n');
        let answer = send(&mut lobby, CLOCK, &me(), &oob(&text), &f);
        // The word is the whole line, cut the same way: 1023 x's.
        let expected = [
            &b"bad connectionless packet from 10.0.0.5:4000:\n"[..],
            &b"x".repeat(1023),
            b"\n",
        ]
        .concat();
        assert_eq!(answer.console[1], dev(&expected));
    }

    #[test]
    fn squeezed_connect_is_decompressed_before_it_is_read() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let mut datagram = b"\xff\xff\xff\xffconnect ".to_vec();
        datagram.extend(packet::pack(
            b"\"\\protocol\\71\\challenge\\0\\qport\\7\\name\\Ryan\"\n",
        ));
        let answer = send(&mut lobby, CLOCK, &local(), &datagram, &f);
        // The decoded userinfo is what the connect carries, with `ip` in front.
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
                act: Act::Connect(Connect {
                    userinfo: b"\\ip\\localhost\\protocol\\71\\challenge\\0\\qport\\7\\name\\Ryan"
                        .to_vec(),
                    qport: 7,
                    challenge: 0,
                    compat: false,
                }),
            }
        );
    }

    #[test]
    fn ten_bytes_of_connect_are_not_squeezed_and_read_as_plain_text() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &me(), b"\xff\xff\xff\xffconnec", &f);
        assert_eq!(
            answer.console,
            vec![
                sv_packet(b"connec"),
                dev(b"bad connectionless packet from 10.0.0.5:4000:\nconnec\n"),
            ]
        );
        assert_eq!(answer.act, Act::Drop);
    }

    #[test]
    fn getinfo_is_answered_with_the_challenge_echoed() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"getinfo abc"), &f);
        let text = listing::answer_getinfo(b"abc", &f.browser, &[])
            .unwrap()
            .text;
        assert!(text.starts_with(b"infoResponse\n"));
        assert!(text.ends_with(b"\\challenge\\abc"));
        assert_eq!(answer.console, vec![sv_packet(b"getinfo")]);
        assert_eq!(answer.act, reply(me(), &text));
    }

    #[test]
    fn getstatus_lists_the_players_and_echoes_the_challenge() {
        let mut lobby = Lobby::new();
        let mut sitting = seat(me(), 7);
        sitting.sitter = Sitter {
            present: true,
            bot: false,
            score: 3,
            ping: 40,
            name: b"Ryan",
        };
        let seats = [sitting];
        let f = facts(&seats);
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"getstatus xyz"), &f);
        let Act::Reply { oob: payloads, .. } = &answer.act else {
            panic!("expected a reply, got {:?}", answer.act);
        };
        let text = &payloads[0];
        assert!(text.starts_with(b"statusResponse\n"));
        let sitters = [Sitter {
            present: true,
            bot: false,
            score: 3,
            ping: 40,
            name: b"Ryan",
        }];
        let direct = listing::answer_getstatus(b"xyz", f.serverinfo, &sitters).unwrap();
        assert_eq!(text, &direct.text);
        assert!(text.ends_with(b"3 40 \"Ryan\"\n"));
        assert_eq!(answer.console, vec![sv_packet(b"getstatus")]);
    }

    #[test]
    fn the_outbound_bucket_refuses_the_eleventh_answer_within_a_period() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        for n in 0..10 {
            let from = peer(n, 27960);
            let answer = send(&mut lobby, CLOCK, &from, &oob(b"getinfo 1"), &f);
            assert!(matches!(answer.act, Act::Reply { .. }), "answer {n}");
        }
        let eleventh = send(&mut lobby, CLOCK, &peer(99, 27960), &oob(b"getinfo 1"), &f);
        assert_eq!(
            eleventh.console,
            vec![
                sv_packet(b"getinfo"),
                dev(b"SVC_Info: rate limit exceeded, dropping request\n"),
            ]
        );
        assert_eq!(eleventh.act, Act::Drop);
    }

    #[test]
    fn an_address_that_asks_too_often_is_refused_before_the_outbound_bucket() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        for _ in 0..10 {
            send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &f);
        }
        let refused = send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &f);
        assert_eq!(
            refused.console,
            vec![
                sv_packet(b"getstatus"),
                dev(b"SVC_Status: rate limit from 10.0.0.5:4000 exceeded, dropping request\n"),
            ]
        );
    }

    #[test]
    fn single_player_answers_no_browser_question() {
        let mut lobby = Lobby::new();
        let f = Facts {
            single_player: true,
            ..facts(&[])
        };
        for (asked, word) in [
            (&b"getinfo 1"[..], &b"getinfo"[..]),
            (b"getstatus 1", b"getstatus"),
        ] {
            let answer = send(&mut lobby, CLOCK, &me(), &oob(asked), &f);
            assert_eq!(answer.act, Act::Drop);
            assert_eq!(answer.console, vec![sv_packet(word)]);
        }
    }

    #[test]
    fn an_overlong_challenge_is_not_answered() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let mut text = b"getinfo ".to_vec();
        text.extend(b"y".repeat(129));
        let answer = send(&mut lobby, CLOCK, &me(), &oob(&text), &f);
        assert_eq!(answer.console, vec![sv_packet(b"getinfo")]);
        assert_eq!(answer.act, Act::Drop);
    }

    #[test]
    fn rcon_with_the_right_password_runs_its_command() {
        let mut lobby = Lobby::new();
        let f = Facts {
            rcon_password: b"pw",
            ..facts(&[])
        };
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"rcon pw kick all"), &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![
                    sv_packet(b"rcon"),
                    note(b"Rcon from 10.0.0.5:4000: kick all\n"),
                ],
                act: Act::Rcon {
                    command: b"kick all".to_vec(),
                },
            }
        );
    }

    #[test]
    fn rcon_with_a_wrong_password_is_logged_and_told_so() {
        let mut lobby = Lobby::new();
        let f = Facts {
            rcon_password: b"pw",
            ..facts(&[])
        };
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"rcon nope x"), &f);
        assert_eq!(
            answer.console,
            vec![
                sv_packet(b"rcon"),
                note(b"Bad rcon from 10.0.0.5:4000: x\n"),
            ]
        );
        assert_eq!(answer.act, reply(me(), b"print\nBad rconpassword.\n"));
    }

    #[test]
    fn rcon_without_a_password_says_so() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"rcon x y"), &f);
        assert_eq!(
            answer.console,
            vec![
                sv_packet(b"rcon"),
                note(b"Bad rcon from 10.0.0.5:4000: y\n")
            ]
        );
        assert_eq!(
            answer.act,
            reply(me(), b"print\nNo rconpassword set on the server.\n")
        );
    }

    #[test]
    fn bad_rcon_attempts_share_one_bucket_and_are_dropped_past_it() {
        let mut lobby = Lobby::new();
        let f = Facts {
            rcon_password: b"pw",
            ..facts(&[])
        };
        // Eleven senders, so no address is refused before the shared bucket.
        for n in 0..10 {
            let answer = send(&mut lobby, CLOCK, &peer(n, 1), &oob(b"rcon x y"), &f);
            assert!(matches!(answer.act, Act::Reply { .. }));
        }
        let dropped = send(&mut lobby, CLOCK, &peer(200, 1), &oob(b"rcon x y"), &f);
        assert_eq!(
            dropped.console,
            vec![
                sv_packet(b"rcon"),
                dev(b"SVC_RemoteCommand: rate limit exceeded, dropping request\n"),
            ]
        );
        assert_eq!(dropped.act, Act::Drop);
        // The right password is never charged to that bucket.
        let right = send(&mut lobby, CLOCK, &peer(201, 1), &oob(b"rcon pw y"), &f);
        assert_eq!(
            right.act,
            Act::Rcon {
                command: b"y".to_vec()
            }
        );
    }

    #[test]
    fn the_flood_gate_refuses_rcon_before_the_password_is_judged() {
        let mut lobby = Lobby::new();
        let f = Facts {
            rcon_password: b"pw",
            ..facts(&[])
        };
        for _ in 0..10 {
            send(&mut lobby, CLOCK, &me(), &oob(b"rcon x y"), &f);
        }
        let refused = send(&mut lobby, CLOCK, &me(), &oob(b"rcon pw y"), &f);
        assert_eq!(
            refused.console,
            vec![
                sv_packet(b"rcon"),
                dev(b"SVC_RemoteCommand: rate limit from 10.0.0.5:4000 exceeded, dropping request\n"),
            ]
        );
        assert_eq!(refused.act, Act::Drop);
    }

    #[test]
    fn clear_keeps_a_flooded_address_flooded() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        for _ in 0..10 {
            send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &f);
        }
        lobby.clear();
        let still = send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &f);
        assert_eq!(still.act, Act::Drop);
        assert_eq!(still.console.len(), 2);
    }

    #[test]
    fn goodbye_is_ignored_and_ipauthorize_is_a_question_only_when_authorizing() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let goodbye = send(&mut lobby, CLOCK, &me(), &oob(b"disconnect"), &f);
        assert_eq!(
            goodbye,
            Answer {
                console: vec![sv_packet(b"disconnect")],
                act: Act::Drop,
            }
        );
        // ipAuthorize is a question only in a build that talks to the authorize server.
        let ipauth = send(&mut lobby, CLOCK, &me(), &oob(b"ipAuthorize 1"), &f);
        assert_eq!(
            ipauth.console,
            vec![
                sv_packet(b"ipAuthorize"),
                dev(b"bad connectionless packet from 10.0.0.5:4000:\nipAuthorize 1\n"),
            ]
        );
        // Authorizing, but no authorize server is known: the sender is not it.
        let authorizing = Facts {
            authorize: Some(Authorize {
                standalone: false,
                server: None,
                game: b"baseoa",
                strict: b"",
            }),
            ..facts(&[])
        };
        let ipauth = send(
            &mut lobby,
            CLOCK,
            &me(),
            &oob(b"ipAuthorize 1"),
            &authorizing,
        );
        assert_eq!(
            ipauth.console,
            vec![
                sv_packet(b"ipAuthorize"),
                note(b"SV_AuthorizeIpPacket: not from authorize server\n"),
            ]
        );
        assert_eq!(ipauth.act, Act::Drop);
    }

    #[test]
    fn getchallenge_is_charged_to_the_outbound_bucket() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        for n in 0..10 {
            let answer = send(
                &mut lobby,
                CLOCK,
                &peer(n, 1),
                &oob(b"getchallenge 1 Quake3Arena"),
                &f,
            );
            assert!(matches!(answer.act, Act::Reply { .. }), "answer {n}");
        }
        let eleventh = send(
            &mut lobby,
            CLOCK,
            &peer(99, 1),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
        );
        assert_eq!(
            eleventh.console,
            vec![
                sv_packet(b"getchallenge"),
                dev(b"SV_GetChallenge: rate limit exceeded, dropping request\n"),
            ]
        );
        assert_eq!(eleventh.act, Act::Drop);
    }

    // --- M2.1b acceptance: the scaffold tests, filled in (plan §3, M2.1b). ---

    /// The loopback peer: a local client, which needs no challenge.
    fn local() -> Peer {
        Peer {
            kind: peer_kind::LOOPBACK,
            ..Peer::default()
        }
    }

    fn clock(ms: i32) -> Clock {
        Clock {
            ms,
            server_time: ms,
        }
    }

    /// A squeezed `connect` datagram carrying `userinfo`, as a client sends
    /// it: the stock server decompresses any packet whose bytes 4 to 10 read
    /// `connect`, so a plain-text one would be read as garbage.
    fn connect_with(userinfo: &[u8]) -> Vec<u8> {
        let mut datagram = b"\xff\xff\xff\xffconnect ".to_vec();
        datagram.extend(packet::pack(&[b"\"", userinfo, b"\"\n"].concat()));
        datagram
    }

    /// Keys a client sends besides the ones the server reads. They make the
    /// userinfo long enough that its Huffman form is shorter than the text: a
    /// shorter one is cut off (`pack`, as `Huff_Compress` cuts it), and the
    /// tail decodes wrong.
    const FILLER: &str = "\\name\\Ryan\\rate\\25000\\snaps\\20\\model\\sarge";

    /// A `connect` for a client with this challenge and qport (protocol 71).
    fn connect_line(challenge: i32, qport: i32) -> Vec<u8> {
        connect_with(
            format!("{FILLER}\\protocol\\71\\challenge\\{challenge}\\qport\\{qport}").as_bytes(),
        )
    }

    /// The first payload of a reply.
    fn payload(act: &Act) -> &[u8] {
        let Act::Reply { oob, .. } = act else {
            panic!("expected a reply, got {act:?}");
        };
        &oob[0]
    }

    /// The number a `challengeResponse` payload carries.
    fn number_in(text: &[u8]) -> i32 {
        core::str::from_utf8(text)
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap()
    }

    fn pending(act: &Act) -> &Pending {
        let Act::Authorize(pending) = act else {
            panic!("expected Authorize, got {act:?}");
        };
        pending
    }

    /// Facts for a build that asks the authorize server (10.0.0.77:27000).
    fn authorizing() -> Facts<'static> {
        Facts {
            authorize: Some(Authorize {
                standalone: false,
                server: Some(peer(77, 27000)),
                game: b"baseoa",
                strict: b"",
            }),
            ..facts(&[])
        }
    }

    #[test]
    fn a_refusal_at_each_gate_before_the_draw_makes_no_draw() {
        let draws = Cell::new(0);
        let mut draw = || {
            draws.set(draws.get() + 1);
            1
        };
        let ask = oob(b"getchallenge 1 Quake3Arena");
        let f = facts(&[]);

        // Single player is silent before anything else.
        let mut lobby = Lobby::new();
        let single = Facts {
            single_player: true,
            ..facts(&[])
        };
        lobby.packet(clock(CLOCK), &me(), &ask, &single, &mut draw);
        assert_eq!(draws.get(), 0, "single player");

        // The address bucket, which the browser questions share.
        let mut lobby = Lobby::new();
        for _ in 0..10 {
            send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &f);
        }
        lobby.packet(clock(CLOCK), &me(), &ask, &f, &mut draw);
        assert_eq!(draws.get(), 0, "address bucket");

        // The outbound bucket, drained by answers to other addresses.
        let mut lobby = Lobby::new();
        for n in 0..10 {
            send(&mut lobby, CLOCK, &peer(n, 27960), &oob(b"getinfo 1"), &f);
        }
        lobby.packet(clock(CLOCK), &peer(99, 27960), &ask, &f, &mut draw);
        assert_eq!(draws.get(), 0, "outbound bucket");

        // The game name: a mismatch, and an empty name without the legacy protocol.
        let mut lobby = Lobby::new();
        lobby.packet(
            clock(CLOCK),
            &peer(50, 1),
            &oob(b"getchallenge 1 Quake2"),
            &f,
            &mut draw,
        );
        lobby.packet(
            clock(CLOCK),
            &peer(51, 1),
            &oob(b"getchallenge 1"),
            &f,
            &mut draw,
        );
        assert_eq!(draws.get(), 0, "game name");

        // Past every gate, the two draws happen.
        lobby.packet(
            clock(CLOCK),
            &peer(52, 1),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
            &mut draw,
        );
        assert_eq!(draws.get(), 2);
    }

    #[test]
    fn an_issue_draws_exactly_twice_and_the_number_is_shifted_and_xored() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let values = [0x1234, 0x5678];
        let calls = Cell::new(0);
        let mut draw = || {
            let value = values[calls.get()];
            calls.set(calls.get() + 1);
            value
        };
        let answer = lobby.packet(
            clock(1000),
            &me(),
            &oob(b"getchallenge 42 Quake3Arena"),
            &f,
            &mut draw,
        );
        assert_eq!(calls.get(), 2);
        let expected = (((0x1234u32 << 16) ^ 0x5678) as i32) ^ 1000;
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"getchallenge")],
                act: reply(
                    me(),
                    format!("challengeResponse {expected} 42 71").as_bytes()
                ),
            }
        );
    }

    #[test]
    fn game_mismatch_is_answered_and_an_empty_name_passes_with_the_legacy_protocol() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"getchallenge 1 Quake2"), &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"getchallenge")],
                act: reply(
                    me(),
                    b"print\nGame mismatch: This is a Quake3Arena server\n"
                ),
            }
        );
        let unnamed = send(&mut lobby, CLOCK, &me(), &oob(b"getchallenge 1"), &f);
        assert_eq!(
            unnamed.act,
            reply(
                me(),
                b"print\nGame mismatch: This is a Quake3Arena server\n"
            )
        );
        let legacy = Facts {
            legacy_protocol: 68,
            ..facts(&[])
        };
        let passed = send(
            &mut lobby,
            CLOCK,
            &peer(6, 1),
            &oob(b"getchallenge 1"),
            &legacy,
        );
        assert!(payload(&passed.act).starts_with(b"challengeResponse "));
    }

    #[test]
    fn challenge_issue_then_connect_admit_then_ping_refusal_then_silent_repeat() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        // Admitted at a ping of 40.
        let asked = send(
            &mut lobby,
            1000,
            &me(),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
        );
        let first = number_in(payload(&asked.act));
        let admitted = send(&mut lobby, 1040, &me(), &connect_line(first, 7), &f);
        assert_eq!(
            admitted.console,
            vec![
                sv_packet(b"connect"),
                dev(b"SVC_DirectConnect ()\n"),
                note(b"Client 0 connecting with 40 challenge ping\n"),
            ]
        );
        assert!(
            matches!(admitted.act, Act::Connect(ref c) if c.challenge == first && c.qport == 7 && !c.compat)
        );

        // A second number, quoted at a ping of 10 against a minimum of 100.
        let strict = Facts {
            min_ping: 100.0,
            ..facts(&[])
        };
        let asked = send(
            &mut lobby,
            2000,
            &me(),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
        );
        let second = number_in(payload(&asked.act));
        let refused = send(&mut lobby, 2010, &me(), &connect_line(second, 7), &strict);
        assert_eq!(
            refused,
            Answer {
                console: vec![
                    sv_packet(b"connect"),
                    dev(b"SVC_DirectConnect ()\n"),
                    dev(b"Client 1 rejected on a too low ping\n"),
                ],
                act: reply(me(), b"print\nServer is for high pings only\n"),
            }
        );

        // Refused once, the entry turns the repeat away without a word.
        let repeat = send(&mut lobby, 2020, &me(), &connect_line(second, 7), &strict);
        assert_eq!(
            repeat,
            Answer {
                console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
                act: Act::Drop,
            }
        );
    }

    #[test]
    fn a_bad_challenge_is_told_so() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &me(), &connect_line(99, 7), &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
                act: reply(me(), b"print\nNo or bad challenge for your address.\n"),
            }
        );
    }

    #[test]
    fn a_banned_address_is_refused_before_the_protocol_test() {
        let mut lobby = Lobby::new();
        ban_me(&mut lobby, false);
        let f = facts(&[]);
        // The protocol is wrong too; the ban is what the client is told.
        let answer = send(
            &mut lobby,
            CLOCK,
            &me(),
            &connect_with(b"\\protocol\\70\\challenge\\1\\qport\\7"),
            &f,
        );
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
                act: reply(me(), b"print\nYou are banned from this server.\n"),
            }
        );
    }

    #[test]
    fn a_protocol_mismatch_is_answered_with_both_versions() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(
            &mut lobby,
            CLOCK,
            &me(),
            &connect_with(b"\\protocol\\70\\challenge\\1\\qport\\7"),
            &f,
        );
        assert_eq!(
            answer,
            Answer {
                console: vec![
                    sv_packet(b"connect"),
                    dev(b"SVC_DirectConnect ()\n"),
                    dev(b"    rejected connect from version 70\n"),
                ],
                act: reply(
                    me(),
                    b"print\nServer uses protocol version 71 (yours is 70).\n"
                ),
            }
        );
    }

    #[test]
    fn with_the_legacy_protocol_set_challenge_and_connect_use_com_protocol() {
        // Audit A1: facts with browser.protocol = legacy_protocol = 68 and
        // protocol = 71. challengeResponse carries 71; connect with 68 is
        // admitted with `compat`; connect with 70 gets the reply naming 71.
        let mut lobby = Lobby::new();
        let mut f = facts(&[]);
        f.browser.protocol = 68;
        f.legacy_protocol = 68;
        let asked = send(
            &mut lobby,
            CLOCK,
            &me(),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
        );
        let number = number_in(payload(&asked.act));
        assert_eq!(
            payload(&asked.act),
            format!("challengeResponse {number} 1 71").as_bytes()
        );

        let legacy = send(
            &mut lobby,
            CLOCK,
            &local(),
            &connect_with(b"\\protocol\\68\\challenge\\0\\qport\\7"),
            &f,
        );
        assert!(matches!(legacy.act, Act::Connect(ref c) if c.compat));

        let other = send(
            &mut lobby,
            CLOCK,
            &local(),
            &connect_with(b"\\protocol\\70\\challenge\\0\\qport\\7"),
            &f,
        );
        assert_eq!(
            other.act,
            reply(
                local(),
                b"print\nServer uses protocol version 71 (yours is 70).\n"
            )
        );
    }

    #[test]
    fn a_quick_reject_too_soon_drops_and_after_the_limit_goes_on() {
        let mut lobby = Lobby::new();
        let mut sitting = seat(me(), 7);
        sitting.last_connect_time = 1000;
        let seats = [sitting];
        let f = Facts {
            reconnect_limit: 5,
            ..facts(&seats)
        };
        // 4000 ms after the seat's connect, under the 5 s limit.
        let soon = send(&mut lobby, 5000, &me(), &connect_line(0, 7), &f);
        assert_eq!(
            soon,
            Answer {
                console: vec![
                    sv_packet(b"connect"),
                    dev(b"SVC_DirectConnect ()\n"),
                    dev(b"10.0.0.5:4000:reconnect rejected : too soon\n"),
                ],
                act: Act::Drop,
            }
        );
        // At the limit the connect goes on, and with no challenge it is refused.
        let later = send(&mut lobby, 6000, &me(), &connect_line(0, 7), &f);
        assert_eq!(
            later.act,
            reply(me(), b"print\nNo or bad challenge for your address.\n")
        );
    }

    #[test]
    fn a_loopback_connect_skips_the_challenge() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        let answer = send(&mut lobby, CLOCK, &local(), &connect_line(0, 7), &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
                act: Act::Connect(Connect {
                    userinfo: b"\\ip\\localhost\\name\\Ryan\\rate\\25000\\snaps\\20\\model\\sarge\\protocol\\71\\challenge\\0\\qport\\7".to_vec(),
                    qport: 7,
                    challenge: 0,
                    compat: false,
                }),
            }
        );
    }

    #[test]
    fn a_userinfo_overflow_is_answered() {
        let mut lobby = Lobby::new();
        let f = facts(&[]);
        // 13 bytes of address text, 1010 of userinfo, 4 more: past 1024.
        let mut info = b"\\protocol\\71\\challenge\\1\\qport\\7\\pad\\".to_vec();
        info.resize(1010, b'x');
        let answer = send(&mut lobby, CLOCK, &me(), &connect_with(&info), &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
                act: reply(
                    me(),
                    b"print\nUserinfo string length exceeded.  Try removing setu cvars from your config.\n"
                ),
            }
        );
    }

    #[test]
    fn the_authorize_path_reports_timed_out_both_ways() {
        let mut lobby = Lobby::new();
        let f = authorizing();
        let ask = |lobby: &mut Lobby, at: i32| {
            send(lobby, at, &me(), &oob(b"getchallenge 1 Quake3Arena"), &f)
        };

        let first = ask(&mut lobby, 1000);
        let p = pending(&first.act);
        assert!(!p.timed_out);
        assert_eq!(p.ask, b"getIpAuthorize 1000 10.0.0.5 baseoa 0 ".to_vec());
        assert_eq!(p.response, b"challengeResponse 1000 1 71".to_vec());

        // 2000 ms since the first wait: under the 5 s limit.
        let second = ask(&mut lobby, 3000);
        assert!(!pending(&second.act).timed_out);

        // 6000 ms since the first wait: let in on the timeout.
        let third = ask(&mut lobby, 7000);
        assert!(pending(&third.act).timed_out);
    }

    #[test]
    fn authorize_unreached_marks_the_entry_so_a_later_connect_is_admitted_with_its_ping() {
        let mut lobby = Lobby::new();
        let f = authorizing();
        let asked = send(
            &mut lobby,
            1000,
            &me(),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
        );
        let p = pending(&asked.act).clone();
        // The host could not reach the authorize server, and sends the fallback.
        lobby.authorize_unreached(p.entry, 1000);
        assert_eq!(p.response, b"challengeResponse 1000 1 71".to_vec());

        let admitted = send(&mut lobby, 1030, &me(), &connect_line(1000, 7), &f);
        assert_eq!(
            admitted.console,
            vec![
                sv_packet(b"connect"),
                dev(b"SVC_DirectConnect ()\n"),
                note(b"Client 0 connecting with 30 challenge ping\n"),
            ]
        );
        assert!(matches!(admitted.act, Act::Connect(ref c) if c.challenge == 1000));
    }

    #[test]
    fn ip_authorize_accept_demo_unknown_failed_and_a_wrong_sender() {
        let mut lobby = Lobby::new();
        let f = authorizing();
        let from_server = peer(77, 27000);

        // Accepted: the reply goes to the peer that asked, and the entry is kept.
        let asked = send(
            &mut lobby,
            1000,
            &me(),
            &oob(b"getchallenge 1 Quake3Arena"),
            &f,
        );
        assert!(matches!(asked.act, Act::Authorize(_)));
        let accepted = send(
            &mut lobby,
            1100,
            &from_server,
            &oob(b"ipAuthorize 1000 accept"),
            &f,
        );
        assert_eq!(
            accepted,
            Answer {
                console: vec![sv_packet(b"ipAuthorize")],
                act: reply(me(), b"challengeResponse 1000 1 71"),
            }
        );

        // Demo: a refusal to the peer that asked, which is then forgotten.
        let asked = send(
            &mut lobby,
            1200,
            &peer(6, 4000),
            &oob(b"getchallenge 2 Quake3Arena"),
            &f,
        );
        assert!(matches!(asked.act, Act::Authorize(_)));
        let demo = send(
            &mut lobby,
            1300,
            &from_server,
            &oob(b"ipAuthorize 1200 demo"),
            &f,
        );
        assert_eq!(
            demo,
            Answer {
                console: vec![sv_packet(b"ipAuthorize")],
                act: reply(peer(6, 4000), b"print\nServer is not a demo server\n"),
            }
        );

        // Unknown with a reason, after which the number is gone.
        send(
            &mut lobby,
            1400,
            &peer(7, 4000),
            &oob(b"getchallenge 3 Quake3Arena"),
            &f,
        );
        let unknown = send(
            &mut lobby,
            1500,
            &from_server,
            &oob(b"ipAuthorize 1400 unknown Trusted"),
            &f,
        );
        assert_eq!(unknown.act, reply(peer(7, 4000), b"print\nTrusted\n"));
        let gone = send(
            &mut lobby,
            1510,
            &from_server,
            &oob(b"ipAuthorize 1400 accept"),
            &f,
        );
        assert_eq!(
            gone.console,
            vec![
                sv_packet(b"ipAuthorize"),
                note(b"SV_AuthorizeIpPacket: challenge not found\n"),
            ]
        );
        assert_eq!(gone.act, Act::Drop);

        // Failed: the reason is what the client is told.
        send(
            &mut lobby,
            1600,
            &peer(8, 4000),
            &oob(b"getchallenge 4 Quake3Arena"),
            &f,
        );
        let failed = send(
            &mut lobby,
            1700,
            &from_server,
            &oob(b"ipAuthorize 1600 deny nope"),
            &f,
        );
        assert_eq!(failed.act, reply(peer(8, 4000), b"print\nnope\n"));

        // Anyone but the authorize server is turned away.
        let stranger = send(
            &mut lobby,
            1800,
            &peer(88, 27000),
            &oob(b"ipAuthorize 1000 accept"),
            &f,
        );
        assert_eq!(
            stranger,
            Answer {
                console: vec![
                    sv_packet(b"ipAuthorize"),
                    note(b"SV_AuthorizeIpPacket: not from authorize server\n"),
                ],
                act: Act::Drop,
            }
        );
    }

    // --- P1-P3 (audit M2.1a) and the paths the scaffold does not name. ---

    #[test]
    fn rcon_and_connect_never_charge_the_outbound_bucket() {
        let mut lobby = Lobby::new();
        let f = Facts {
            rcon_password: b"pw",
            ..facts(&[])
        };
        // Twenty answers from twenty addresses; if either word charged the
        // outbound bucket, the getinfo below would be refused.
        for n in 0..10 {
            send(&mut lobby, CLOCK, &peer(n, 1), &oob(b"rcon pw y"), &f);
            send(
                &mut lobby,
                CLOCK,
                &peer(n + 100, 1),
                &connect_line(1, 7),
                &f,
            );
        }
        let answer = send(&mut lobby, CLOCK, &peer(200, 27960), &oob(b"getinfo 1"), &f);
        assert!(matches!(answer.act, Act::Reply { .. }));
    }

    #[test]
    fn single_player_is_silent_and_never_charges_the_address() {
        let mut lobby = Lobby::new();
        let single = Facts {
            single_player: true,
            ..facts(&[])
        };
        for _ in 0..11 {
            let answer = send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &single);
            assert_eq!(answer.act, Act::Drop);
        }
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"getstatus 1"), &facts(&[]));
        assert!(matches!(answer.act, Act::Reply { .. }));
    }

    #[test]
    fn a_browser_note_is_printed_before_the_reply() {
        let mut lobby = Lobby::new();
        let mut f = facts(&[]);
        f.browser.hostname = b"no;name";
        let answer = send(&mut lobby, CLOCK, &me(), &oob(b"getinfo 1"), &f);
        assert_eq!(
            answer.console,
            vec![
                sv_packet(b"getinfo"),
                note(b"^3Can't use keys or values with a ';': hostname = no;name\n"),
            ]
        );
        assert!(matches!(answer.act, Act::Reply { .. }));
    }

    #[test]
    fn connect_complains_about_each_bot_seat_it_compares() {
        let mut lobby = Lobby::new();
        let seats = [seat(bot(), 0xffff), seat(me(), 1), seat(bot(), 0xffff)];
        let f = facts(&seats);
        let answer = send(&mut lobby, CLOCK, &bot(), &connect_line(1, 9), &f);
        assert_eq!(
            answer,
            Answer {
                console: vec![
                    sv_packet(b"connect"),
                    dev(b"SVC_DirectConnect ()\n"),
                    note(b"NET_CompareBaseAdr: bad address type\n"),
                    note(b"NET_CompareBaseAdr: bad address type\n"),
                ],
                act: reply(bot(), b"print\nNo or bad challenge for your address.\n"),
            }
        );
    }

    /// The host's `NET_StringToAdr` for the ban tests' addresses.
    fn resolve_ban(text: &[u8]) -> Option<Spelled> {
        let (address, spelled) = match text {
            b"10.0.0.0" => (ban_v4(10, 0, 0, 0), "10.0.0.0"),
            b"10.0.0.1" => (ban_v4(10, 0, 0, 1), "10.0.0.1"),
            b"10.1.0.0" => (ban_v4(10, 1, 0, 0), "10.1.0.0"),
            b"10.1.2.3" => (ban_v4(10, 1, 2, 3), "10.1.2.3"),
            b"10.9.0.0" => (ban_v4(10, 9, 0, 0), "10.9.0.0"),
            b"192.168.1.1" => (ban_v4(192, 168, 1, 1), "192.168.1.1"),
            b"localhost" => (
                Address {
                    family: Family::Loopback,
                    bytes: [0; 16],
                },
                "loopback",
            ),
            _ => return None,
        };
        Some(Spelled {
            address,
            text: spelled.as_bytes().to_vec(),
        })
    }

    fn ban_v4(a: u8, b: u8, c: u8, d: u8) -> Address {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&[a, b, c, d]);
        Address {
            family: Family::V4,
            bytes,
        }
    }

    fn ban_facts<'a>(running: bool, ban_file: bool, seats: &'a [BanSeat<'a>]) -> BanFacts<'a> {
        BanFacts {
            running,
            ban_file,
            seats,
        }
    }

    /// Runs one command line (`Cmd_Argv` split on spaces).
    fn ban_command(lobby: &mut Lobby, order: BanOrder, line: &str, facts: &BanFacts<'_>) -> Bans {
        let argv: Vec<&[u8]> = line.split(' ').map(str::as_bytes).collect();
        lobby.bans(order, &argv, facts, &mut resolve_ban)
    }

    fn ban_read(lobby: &mut Lobby, text: &[u8]) {
        lobby.read_bans(text, &mut resolve_ban);
    }

    /// What `listbans` prints now.
    fn ban_listing(lobby: &mut Lobby) -> Vec<Line> {
        let facts = ban_facts(true, true, &[]);
        ban_command(lobby, BanOrder::List, "listbans", &facts).console
    }

    fn ban_write(text: &[u8]) -> Option<BanFile> {
        Some(BanFile::Write(text.to_vec()))
    }

    #[test]
    fn rehash_asks_for_the_file_and_reads_it_back_keeping_stale_slots() {
        let mut lobby = Lobby::new();
        let facts = ban_facts(true, true, &[]);
        assert_eq!(
            ban_command(&mut lobby, BanOrder::Rehash, "rehashbans", &facts),
            Bans {
                console: vec![],
                file: Some(BanFile::Read),
            }
        );
        ban_read(
            &mut lobby,
            b"0 10.0.0.0 8\n1 10.1.2.3 16\n0 nonsense.host 9\n",
        );
        assert_eq!(
            ban_listing(&mut lobby),
            [
                note(b"Ban #1: 10.0.0.0/8\n"),
                note(b"Ban #2: /0\n"),
                note(b"Except #1: 10.1.2.3/16\n"),
            ]
        );
        // A line that does not read keeps slot 0's subnet (8) and kind (ban).
        ban_read(&mut lobby, b"0 nonsense.host 24\n");
        assert_eq!(ban_listing(&mut lobby), [note(b"Ban #1: /8\n")]);
        assert_eq!(
            ban_command(&mut lobby, BanOrder::Flush, "flushbans", &facts),
            Bans {
                console: vec![note(b"All bans and exceptions have been deleted.\n")],
                file: ban_write(b""),
            }
        );
        // Flushing keeps the slots; slot 0 still gives the subnet, whatever kind is written.
        ban_read(&mut lobby, b"1 nonsense.host 32\n");
        assert_eq!(ban_listing(&mut lobby), [note(b"Ban #1: /8\n")]);
    }

    #[test]
    fn listbans_numbers_bans_and_exceptions_apart() {
        let mut lobby = Lobby::new();
        ban_read(&mut lobby, b"0 10.0.0.0 8\n1 10.1.2.3 16\n0 10.1.0.0 16\n");
        assert_eq!(
            ban_listing(&mut lobby),
            [
                note(b"Ban #1: 10.0.0.0/8\n"),
                note(b"Ban #2: 10.1.0.0/16\n"),
                note(b"Except #1: 10.1.2.3/16\n"),
            ]
        );
    }

    #[test]
    fn banaddr_judges_supersedes_sweeps_and_writes_the_file() {
        let facts = ban_facts(true, true, &[]);
        let mut lobby = Lobby::new();
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 10.0.0.0/8",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban: 10.0.0.0/8\n")],
                file: ban_write(b"0 10.0.0.0 8\n"),
            }
        );
        // A wider ban already covers this one: refused, nothing written.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 10.1.0.0/16",
                &facts
            ),
            Bans {
                console: vec![note(b"Error: Ban 10.0.0.0/8 supersedes ban 10.1.0.0/16\n")],
                file: None,
            }
        );
        // An exception under the ban is fine.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: true },
                "exceptaddr 10.1.0.0/16",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban exception: 10.1.0.0/16\n")],
                file: ban_write(b"0 10.0.0.0 8\n1 10.1.0.0 16\n"),
            }
        );
        // The same exception again is refused against the exception.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: true },
                "exceptaddr 10.1.0.0/16",
                &facts
            ),
            Bans {
                console: vec![note(
                    b"Error: Exception 10.1.0.0/16 supersedes exception 10.1.0.0/16\n"
                )],
                file: None,
            }
        );
        // A bad name cuts the text at the slash.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr nonsense.host/8",
                &facts
            ),
            Bans {
                console: vec![note(b"Error: Invalid address nonsense.host\n")],
                file: None,
            }
        );

        // A narrower ban that a wider one covers goes (the sweep).
        let mut lobby = Lobby::new();
        ban_command(
            &mut lobby,
            BanOrder::Add { exception: false },
            "banaddr 10.1.2.3/32",
            &facts,
        );
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 10.0.0.0/8",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban: 10.0.0.0/8\n")],
                file: ban_write(b"0 10.0.0.0 8\n"),
            }
        );

        // A subnet out of range is the whole address.
        let mut lobby = Lobby::new();
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 10.9.0.0/99",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban: 10.9.0.0/32\n")],
                file: ban_write(b"0 10.9.0.0 32\n"),
            }
        );
    }

    #[test]
    fn banaddr_by_client_number_uses_the_seat_address() {
        let none = Address {
            family: Family::Other,
            bytes: [0; 16],
        };
        let seats = [
            BanSeat {
                in_use: true,
                address: ban_v4(10, 0, 0, 1),
                text: b"10.0.0.1",
            },
            BanSeat {
                in_use: false,
                address: none,
                text: b"",
            },
            BanSeat {
                in_use: true,
                address: none,
                text: b"bot",
            },
            BanSeat {
                in_use: true,
                address: Address {
                    family: Family::Loopback,
                    bytes: [0; 16],
                },
                text: b"loopback",
            },
        ];
        let facts = ban_facts(true, true, &seats);
        let mut lobby = Lobby::new();
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 0",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban: 10.0.0.1/32\n")],
                file: ban_write(b"0 10.0.0.1 32\n"),
            }
        );
        let notes = |texts: &[&[u8]]| texts.iter().map(|text| note(text)).collect::<Vec<Line>>();
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 1",
                &facts
            )
            .console,
            notes(&[
                b"Client 1 is not active\n",
                b"Error: Playernum 1 does not exist.\n"
            ])
        );
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 9",
                &facts
            )
            .console,
            notes(&[
                b"Bad client slot: 9\n",
                b"Error: Playernum 9 does not exist.\n"
            ])
        );
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr x",
                &facts
            )
            .console,
            notes(&[
                b"Bad slot number: x\n",
                b"Error: Playernum x does not exist.\n"
            ])
        );
        for line in ["banaddr 2", "banaddr 3 8"] {
            assert_eq!(
                ban_command(&mut lobby, BanOrder::Add { exception: false }, line, &facts).console,
                notes(&[b"Error: Can ban players connected via the internet only.\n"])
            );
        }
        // The list is judged with the seat's address and the mask given.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 0 99",
                &facts
            )
            .console,
            notes(&[b"Error: Ban 10.0.0.1/32 supersedes ban 10.0.0.1/32\n"])
        );
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 0 8",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban: 10.0.0.1/8\n")],
                file: ban_write(b"0 10.0.0.1 8\n"),
            }
        );
    }

    #[test]
    fn bandel_by_address_and_by_number() {
        let facts = ban_facts(true, true, &[]);
        let mut lobby = Lobby::new();
        ban_read(
            &mut lobby,
            b"0 10.0.0.0 8\n0 10.1.0.0 16\n1 10.1.2.3 24\n0 192.168.1.1 32\n",
        );
        // By address: the ban at /16 and the ones inside it are lifted, the wider one stays.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: false },
                "bandel 10.1.0.0/16",
                &facts
            ),
            Bans {
                console: vec![note(b"Deleting ban 10.1.0.0/16\n")],
                file: ban_write(b"0 10.0.0.0 8\n1 10.1.2.3 24\n0 192.168.1.1 32\n"),
            }
        );
        // By number: bans are counted on their own (bans 1 and 2 are 10.0.0.0 and 192.168.1.1).
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: false },
                "bandel 2",
                &facts
            ),
            Bans {
                console: vec![note(b"Deleting ban 192.168.1.1/32\n")],
                file: ban_write(b"0 10.0.0.0 8\n1 10.1.2.3 24\n"),
            }
        );
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: true },
                "exceptdel 1",
                &facts
            ),
            Bans {
                console: vec![note(b"Deleting exception 10.1.2.3/24\n")],
                file: ban_write(b"0 10.0.0.0 8\n"),
            }
        );
        // Past the count of all entries: refused, nothing written.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: false },
                "bandel 5",
                &facts
            ),
            Bans {
                console: vec![note(b"Error: Invalid ban number given\n")],
                file: None,
            }
        );
        // An address that is not listed deletes nothing, and the file is still saved.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: false },
                "bandel 10.1.2.3/32",
                &facts
            ),
            Bans {
                console: vec![],
                file: ban_write(b"0 10.0.0.0 8\n"),
            }
        );
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: false },
                "bandel",
                &facts
            ),
            Bans {
                console: vec![note(b"Usage: bandel (ip[/subnet] | num)\n")],
                file: None,
            }
        );
    }

    #[test]
    fn flushbans_empties_the_list_and_the_file() {
        let facts = ban_facts(true, true, &[]);
        let mut lobby = Lobby::new();
        ban_read(&mut lobby, b"0 10.0.0.0 8\n1 10.1.2.3 16\n");
        assert_eq!(
            ban_command(&mut lobby, BanOrder::Flush, "flushbans", &facts),
            Bans {
                console: vec![note(b"All bans and exceptions have been deleted.\n")],
                file: ban_write(b""),
            }
        );
        assert!(ban_listing(&mut lobby).is_empty());
        // No ban file set: nothing is written.
        let unset = ban_facts(true, false, &[]);
        assert_eq!(
            ban_command(&mut lobby, BanOrder::Flush, "flushbans", &unset).file,
            None
        );
    }

    /// D2: `Rehash` with `running: false` still clears the count and asks
    /// for the file.
    #[test]
    fn every_order_but_rehash_refuses_when_the_server_is_not_running() {
        let mut lobby = Lobby::new();
        ban_read(&mut lobby, b"0 10.0.0.0 8\n");
        let stopped = ban_facts(false, true, &[]);
        for (order, line) in [
            (BanOrder::List, "listbans"),
            (BanOrder::Add { exception: false }, "banaddr 10.9.0.0/16"),
            (BanOrder::Add { exception: true }, "exceptaddr 10.9.0.0/16"),
            (BanOrder::Delete { exception: false }, "bandel 10.0.0.0/8"),
            (BanOrder::Delete { exception: true }, "exceptdel 1"),
            (BanOrder::Flush, "flushbans"),
        ] {
            assert_eq!(
                ban_command(&mut lobby, order, line, &stopped),
                Bans {
                    console: vec![note(b"Server is not running.\n")],
                    file: None,
                },
                "{line}"
            );
        }
        assert_eq!(
            ban_command(&mut lobby, BanOrder::Rehash, "rehashbans", &stopped),
            Bans {
                console: vec![],
                file: Some(BanFile::Read),
            }
        );
        // The count was cleared even though the server is not running.
        assert!(ban_listing(&mut lobby).is_empty());
    }

    /// D1: an unreadable line keeps its slot (old exception flag and
    /// subnet, `Family::Other`, counted, never matching a connect), and
    /// `listbans`, the saved file and `bandel <num>` spell it as `""`.
    #[test]
    fn an_unreadable_rehash_line_keeps_the_slot_and_spells_it_empty() {
        let facts = ban_facts(true, true, &[]);
        let mut lobby = Lobby::new();
        ban_read(&mut lobby, b"0 10.0.0.0 8\n1 10.1.2.3 16\n");
        // Slot 0 is unreadable: it keeps the ban at /8. Slot 1 is a ban now.
        ban_read(&mut lobby, b"1 nonsense.host 24\n0 10.1.0.0 16\n");
        assert_eq!(
            ban_listing(&mut lobby),
            [note(b"Ban #1: /8\n"), note(b"Ban #2: 10.1.0.0/16\n")]
        );
        // The saved file spells the unreadable slot as an empty address.
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Add { exception: false },
                "banaddr 10.0.0.0/8",
                &facts
            ),
            Bans {
                console: vec![note(b"Added ban: 10.0.0.0/8\n")],
                file: ban_write(b"0  8\n0 10.0.0.0 8\n"),
            }
        );
        // `bandel 1` names the unreadable slot, spelled as "".
        assert_eq!(
            ban_command(
                &mut lobby,
                BanOrder::Delete { exception: false },
                "bandel 1",
                &facts
            ),
            Bans {
                console: vec![note(b"Deleting ban /8\n")],
                file: ban_write(b"0 10.0.0.0 8\n"),
            }
        );
    }

    /// The connect ban test reads the list the ban commands and a rehash
    /// built (M2.4b): a ban refuses, an exception to it lets the address
    /// through to the next test, and a flush forgets the ban.
    #[test]
    fn connect_reads_the_owned_ban_list() {
        let refused = Answer {
            console: vec![sv_packet(b"connect"), dev(b"SVC_DirectConnect ()\n")],
            act: reply(me(), b"print\nYou are banned from this server.\n"),
        };
        let connect = |lobby: &mut Lobby| {
            send(
                lobby,
                CLOCK,
                &me(),
                &connect_with(b"\\protocol\\70\\challenge\\1\\qport\\7"),
                &facts(&[]),
            )
        };
        let mut lobby = Lobby::new();
        assert_ne!(connect(&mut lobby), refused);
        ban_me(&mut lobby, false);
        assert_eq!(connect(&mut lobby), refused);
        // The ban's exception: same address, so the ban no longer refuses.
        lobby.read_bans(b"0 10.0.0.5 32\n1 10.0.0.5 32\n", &mut |text| {
            Some(Spelled {
                address: ban_address(&me()),
                text: text.to_vec(),
            })
        });
        assert_ne!(connect(&mut lobby), refused);
        let running = ban_facts(true, false, &[]);
        ban_command(&mut lobby, BanOrder::Flush, "flushbans", &running);
        ban_me(&mut lobby, false);
        assert_eq!(connect(&mut lobby), refused);
        ban_command(&mut lobby, BanOrder::Flush, "flushbans", &running);
        assert_ne!(connect(&mut lobby), refused);
    }

    /// The host's storage for one ban command's answer
    /// (`IDT3_BANS_ARENA`, `IDT3_BANS_SPANS` in `server.h`) is above the
    /// largest answer: a full `listbans` and a full ban file, with the
    /// longest address text.
    #[test]
    fn largest_ban_answer_fits_the_host_storage() {
        const ARENA: usize = 131072;
        const SPANS: usize = 2112;
        let long = [b'9'; 47];
        let file: Vec<u8> = (0..BAN_LIMIT - 1)
            .flat_map(|i| {
                let mut line = format!("{} ", i % 2).into_bytes();
                line.extend_from_slice(&long);
                line.extend_from_slice(b" 128\n");
                line
            })
            .collect();
        let mut lobby = Lobby::new();
        lobby.read_bans(&file, &mut |_| {
            Some(Spelled {
                address: ban_v4(10, 0, 0, 1),
                text: long.to_vec(),
            })
        });
        let running = ban_facts(true, true, &[]);
        let listed = ban_command(&mut lobby, BanOrder::List, "listbans", &running);
        let used: usize = listed.console.iter().map(|l| l.text.len() + 1).sum();
        assert!(used <= ARENA && listed.console.len() <= SPANS);
        // The last slot goes in through banaddr, which writes the whole file.
        let added = ban_command(
            &mut lobby,
            BanOrder::Add { exception: false },
            "banaddr 10.0.0.0/8",
            &running,
        );
        let Some(BanFile::Write(text)) = added.file else {
            panic!("the file is written");
        };
        assert!(
            text.len()
                + 1
                + added
                    .console
                    .iter()
                    .map(|l| l.text.len() + 1)
                    .sum::<usize>()
                <= ARENA
        );
    }
}
