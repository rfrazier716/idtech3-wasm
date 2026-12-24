//! Drives `server::Lobby` with a datagram stream and prints what came out,
//! one line per effect, in the words of driver.c (the reference arms of
//! `sv_main.c`/`sv_client.c` built with stubs). check.py builds both and
//! the lines have to be equal. This program is the host (plan M2.2, D2): it
//! performs every act the way the product's C does from M2.3 on.
//!
//! usage: drive STREAM [FAULT]      drive --faults
//! A fault spoils one thing on the way in or out. 0 changes nothing. The
//! do-nothing stand-in is `driver.c` built with `stub.c`, not a fault here.
use server::lobby::{
    Act, Answer, Authorize, BanFacts, BanOrder, Clock, Facts, Lobby, Seat, Spelled,
};
use server::{Address, Ban, Family, Peer, Sitter, peer_kind};

/// `AUTHORIZE_SERVER_NAME`, `PORT_AUTHORIZE` and `BASEGAME` (qcommon.h,
/// q_shared.h; a build without STANDALONE).
const AUTHORIZE_NAME: &str = "authorize.quake3arena.com";
const AUTHORIZE_PORT: u16 = 27952;
const BASEGAME: &[u8] = b"baseq3";
/// The kind of a bot's address (`NA_BOT`).
const KIND_BOT: u8 = 1;
/// The seat state from which a seat is shown to browsers (`CS_CONNECTED`).
const CONNECTED: i32 = 2;

/// The faults, each a way the lobby or its host could be wrong.
const FAULTS: &[&str] = &[
    "the authorize fallback marks the wrong challenge entry",
    "IPv6 senders share one flood bucket (and one challenge address)",
    "getinfo drops the hostname",
    "rcon with a bad password runs the command",
    "routing does not see the last seat",
    "getchallenge draws before the outbound bucket refuses",
    "the translated port is not taken over",
    "the authorize timeout is not honored",
    "a resolved authorize server is not remembered",
    "connect sees the server's own protocol as the legacy one",
    "the LAN flag is lost",
    "a clear forgets nothing",
];

/// One datagram as the stream gives it.
pub struct Datagram {
    pub clock: Clock,
    pub from: Peer,
    /// `NET_AdrToString(from)`.
    pub from_text: Vec<u8>,
    pub from_lan: bool,
    pub bytes: Vec<u8>,
}

/// A seat as the stream gives it (`client_t` fields the lobby reads).
#[derive(Clone, Default)]
pub struct SeatRow {
    /// `cl->state`: 0 free, 1 zombie, 2 connected, 3 primed, 4 active.
    pub state: i32,
    pub peer: Peer,
    pub qport: i32,
    pub last_connect_time: i32,
    pub score: i32,
    pub ping: i32,
    pub name: Vec<u8>,
}

/// The settings and seats every following datagram is judged against,
/// owned, so that `Facts` can borrow them.
#[derive(Clone)]
pub struct Setting {
    /// `com_protocol->integer` (`Facts::protocol`). Set apart from the
    /// browser facts' protocol, which is `com_legacyprotocol` when that is
    /// above zero (audit A1); the streams cover both equal and 71 vs 68.
    pub protocol: i32,
    pub legacy_protocol: i32,
    /// `build standalone`: no authorize server at all (`Facts::authorize`
    /// is `None`).
    pub standalone_build: bool,
    pub single_player: bool,
    pub rcon_password: Vec<u8>,
    pub serverinfo: Vec<u8>,
    pub min_ping: f32,
    pub max_ping: f32,
    pub reconnect_limit: i32,
    pub gamename: Vec<u8>,
    pub hostname: Vec<u8>,
    pub mapname: Vec<u8>,
    pub voice: Vec<u8>,
    /// `fs_game`.
    pub game: Vec<u8>,
    pub private_seats: i32,
    pub gametype: i32,
    pub pure: i32,
    pub needpass: i32,
    /// `com_standalone->integer`.
    pub standalone: bool,
    /// `svs.authorizeAddress` when the setting starts.
    pub authorize_server: Option<Peer>,
    /// What resolving `AUTHORIZE_SERVER_NAME` gives.
    pub resolve: Option<Peer>,
    /// `sv_strictAuth->string`.
    pub strict: Vec<u8>,
    /// `sv_maxclients` seats.
    pub seats: Vec<SeatRow>,
    pub bans: Vec<Ban>,
}

impl Setting {
    fn new(standalone_build: bool) -> Self {
        Setting {
            protocol: 71,
            legacy_protocol: 0,
            standalone_build,
            single_player: false,
            rcon_password: Vec::new(),
            serverinfo: Vec::new(),
            min_ping: 0.0,
            max_ping: 0.0,
            reconnect_limit: 0,
            gamename: Vec::new(),
            hostname: Vec::new(),
            mapname: Vec::new(),
            voice: Vec::new(),
            game: Vec::new(),
            private_seats: 0,
            gametype: 0,
            pure: 0,
            needpass: 0,
            standalone: false,
            authorize_server: None,
            resolve: None,
            strict: Vec::new(),
            seats: vec![SeatRow::default(); 8],
            bans: Vec::new(),
        }
    }
}

/// One step of a stream.
pub enum Event {
    /// The settings from here on.
    Set(Setting),
    /// A datagram to answer.
    Packet(Datagram),
    /// `SV_DropClient`'s forget.
    Forget(Peer),
    /// `SV_Shutdown`.
    Clear,
    /// The next values the scripted `rand()` returns, shared with driver.c.
    Rand(Vec<i32>),
}

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// `KIND:ADDR:PORT:SCOPE`, or `none`.
fn peer(token: &str) -> Option<Peer> {
    if token == "none" {
        return None;
    }
    let parts: Vec<&str> = token.split(':').collect();
    let mut address = [0; 16];
    let bytes = unhex(parts[1]);
    address[..bytes.len()].copy_from_slice(&bytes);
    Some(Peer {
        kind: parts[0].parse().expect("kind"),
        address,
        port: parts[2].parse().expect("port"),
        scope: parts[3].parse().expect("scope"),
    })
}

/// `SV_BanRecord`: the family and bytes a ban is kept with.
fn ban_address(peer: &Peer) -> Address {
    let (family, width) = match peer.kind {
        peer_kind::LOOPBACK => (Family::Loopback, 0),
        peer_kind::IP => (Family::V4, 4),
        peer_kind::IP6 => (Family::V6, 16),
        _ => (Family::Other, 0),
    };
    let mut bytes = [0; 16];
    bytes[..width].copy_from_slice(&peer.address[..width]);
    Address { family, bytes }
}

/// Reads a stream file (format: README.md).
pub fn read_stream(text: &str) -> Vec<Event> {
    let mut events = Vec::new();
    let mut standalone_build = false;
    let mut setting: Option<Setting> = None;
    let flush = |setting: &mut Option<Setting>, events: &mut Vec<Event>| {
        if let Some(s) = setting.take() {
            events.push(Event::Set(s));
        }
    };
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(&head) = words.first() else { continue };
        let arg = |i: usize| words[i];
        let int = |i: usize| -> i32 { words[i].parse().expect("integer") };
        if let Some(s) = setting.as_mut() {
            let mut taken = true;
            match head {
                "maxclients" => s.seats = vec![SeatRow::default(); int(1) as usize],
                "protocol" => s.protocol = int(1),
                "legacy" => s.legacy_protocol = int(1),
                "single" => s.single_player = int(1) != 0,
                "rcon" => s.rcon_password = unhex(arg(1)),
                "serverinfo" => s.serverinfo = unhex(arg(1)),
                "minping" => s.min_ping = arg(1).parse().expect("float"),
                "maxping" => s.max_ping = arg(1).parse().expect("float"),
                "recon" => s.reconnect_limit = int(1),
                "gamename" => s.gamename = unhex(arg(1)),
                "hostname" => s.hostname = unhex(arg(1)),
                "mapname" => s.mapname = unhex(arg(1)),
                "voice" => s.voice = unhex(arg(1)),
                "game" => s.game = unhex(arg(1)),
                "private" => s.private_seats = int(1),
                "gametype" => s.gametype = int(1),
                "pure" => s.pure = int(1),
                "needpass" => s.needpass = int(1),
                "standalone" => s.standalone = int(1) != 0,
                "authserver" => s.authorize_server = peer(arg(1)),
                "resolve" => s.resolve = peer(arg(1)),
                "strict" => s.strict = unhex(arg(1)),
                "seat" => {
                    s.seats[int(1) as usize] = SeatRow {
                        state: int(2),
                        peer: peer(arg(3)).expect("seat peer"),
                        qport: int(4),
                        last_connect_time: int(5),
                        score: int(6),
                        ping: int(7),
                        name: unhex(arg(8)),
                    }
                }
                "ban" => s.bans.push(Ban {
                    address: ban_address(&peer(arg(1)).expect("ban peer")),
                    subnet: int(2),
                    exception: int(3) != 0,
                }),
                _ => taken = false,
            }
            if taken {
                continue;
            }
            flush(&mut setting, &mut events);
        }
        match head {
            "build" => standalone_build = arg(1) == "standalone",
            "setting" => setting = Some(Setting::new(standalone_build)),
            "rand" => events.push(Event::Rand(
                words[1..]
                    .iter()
                    .map(|w| w.parse().expect("rand"))
                    .collect(),
            )),
            "forget" => events.push(Event::Forget(peer(arg(1)).expect("forget peer"))),
            "clear" => events.push(Event::Clear),
            "packet" => {
                let field = |name: &str| -> &str {
                    words[1..]
                        .iter()
                        .find_map(|w| w.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
                        .unwrap_or_else(|| panic!("packet without {name}"))
                };
                events.push(Event::Packet(Datagram {
                    clock: Clock {
                        ms: field("ms").parse().expect("ms"),
                        server_time: field("time").parse().expect("time"),
                    },
                    from: peer(field("from")).expect("from"),
                    from_text: unhex(field("text")),
                    from_lan: field("lan") == "1",
                    bytes: unhex(field("bytes")),
                }));
            }
            other => panic!("unknown stream line {other}"),
        }
    }
    flush(&mut setting, &mut events);
    events
}

/// The seat rows of a setting as the lobby reads them, built per datagram
/// by the caller (amendment D1: `Seat` borrows its sitter's name, so an
/// owned `Setting` cannot lend `&[Seat]` itself; C fills the same list per
/// call from live memory).
pub fn seat_views(setting: &Setting) -> Vec<Seat<'_>> {
    setting
        .seats
        .iter()
        .map(|row| {
            let present = row.state >= CONNECTED;
            Seat {
                in_use: row.state != 0,
                peer: row.peer,
                qport: row.qport,
                last_connect_time: row.last_connect_time,
                sitter: Sitter {
                    present,
                    bot: row.peer.kind == KIND_BOT,
                    score: if present { row.score } else { 0 },
                    ping: row.ping,
                    name: &row.name,
                },
            }
        })
        .collect()
}

/// The `Facts` a setting describes for one datagram, over the seat rows
/// `seat_views` built (amendment D1). The authorize server is the host's
/// (`svs.authorizeAddress`), passed in as the setting's.
pub fn facts<'a>(setting: &'a Setting, seats: &'a [Seat<'a>], datagram: &'a Datagram) -> Facts<'a> {
    let game: &[u8] = if setting.game.is_empty() {
        BASEGAME
    } else {
        &setting.game
    };
    Facts {
        seats,
        browser: server::Facts {
            gamename: &setting.gamename,
            protocol: if setting.legacy_protocol > 0 && !setting.standalone_build {
                setting.legacy_protocol
            } else {
                setting.protocol
            },
            hostname: &setting.hostname,
            mapname: &setting.mapname,
            private_seats: setting.private_seats,
            gametype: setting.gametype,
            pure: setting.pure,
            needpass: setting.needpass,
            voice: &setting.voice,
            min_ping: setting.min_ping as i32,
            max_ping: setting.max_ping as i32,
            game: &setting.game,
        },
        serverinfo: &setting.serverinfo,
        single_player: setting.single_player,
        rcon_password: &setting.rcon_password,
        min_ping: setting.min_ping,
        max_ping: setting.max_ping,
        reconnect_limit: setting.reconnect_limit,
        protocol: setting.protocol,
        // Without LEGACY_PROTOCOL (a STANDALONE build) there is none.
        legacy_protocol: if setting.standalone_build {
            0
        } else {
            setting.legacy_protocol
        },
        from_text: &datagram.from_text,
        from_lan: datagram.from_lan,
        authorize: (!setting.standalone_build).then_some(Authorize {
            standalone: setting.standalone,
            server: setting.authorize_server,
            game,
            strict: &setting.strict,
        }),
    }
}

/// Text as both drivers print it: `\\`, `\n`, `\xHH` outside 0x20..0x7e.
fn escape(text: &[u8]) -> String {
    let mut out = String::new();
    for &b in text {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out
}

fn peer_text(p: &Peer) -> String {
    let width = match p.kind {
        peer_kind::IP => 4,
        peer_kind::IP6 => 16,
        _ => 0,
    };
    let address: String = p.address[..width]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let address = if address.is_empty() {
        "-".into()
    } else {
        address
    };
    format!("{}:{}:{}:{}", p.kind, address, p.port, p.scope)
}

/// What the host did once the lobby answered, in order.
enum Effect {
    Send(Peer, Vec<u8>),
    Game(usize),
    Connect(server::lobby::Connect),
    Exec(Vec<u8>),
}

/// Prints one handling as driver.c prints it: every console line with its
/// developer flag (the lobby's, then the host's own), every other effect in
/// order, then the number of draws. (The scaffold's `print_answer(out,
/// answer, draws)` gains the host's lines and effects: plan M2.2 D2/D3.)
pub fn print_answer(
    out: &mut String,
    answer: &Answer,
    host: &[(bool, Vec<u8>)],
    effects: &[Effect],
    draws: usize,
) {
    let lines = answer
        .console
        .iter()
        .map(|l| (l.developer, &l.text[..]))
        .chain(host.iter().map(|(d, t)| (*d, &t[..])));
    for (developer, text) in lines {
        let kind = if developer { "dev" } else { "note" };
        out.push_str(&format!("console {kind} {}\n", escape(text)));
    }
    for effect in effects {
        match effect {
            Effect::Send(to, text) => {
                out.push_str(&format!("send {} {}\n", peer_text(to), escape(text)))
            }
            Effect::Game(seat) => out.push_str(&format!("game {seat}\n")),
            Effect::Connect(c) => out.push_str(&format!(
                "connect qport={} challenge={} compat={} userinfo={}\n",
                c.qport,
                c.challenge,
                c.compat as i32,
                escape(&c.userinfo)
            )),
            Effect::Exec(command) => out.push_str(&format!("exec {}\n", escape(command))),
        }
    }
    out.push_str(&format!("draws {draws}\n"));
}

/// The scripted `rand()`: the queued values, then a fixed sequence by the
/// number of draws so far (driver.c's `DriverRand`).
struct Draws {
    queued: std::collections::VecDeque<i32>,
    total: i32,
}

impl Draws {
    fn next(&mut self) -> i32 {
        let value = self
            .queued
            .pop_front()
            .unwrap_or((self.total.wrapping_mul(7919).wrapping_add(13)) & 0x7fff);
        self.total += 1;
        value
    }
}

/// Replaces the lobby's ban list with a setting's (the reference driver
/// resets `serverBans` at each setting): `flushbans`, then a saved ban file
/// whose address of line `i` is the number `i`, which the host resolves to
/// the setting's address. Saved subnets are repaired by family (the
/// rehash's rule), so the stream's subnets are valid for their family.
fn seed_bans(lobby: &mut Lobby, bans: &[Ban]) {
    let running = BanFacts {
        running: true,
        ban_file: false,
        seats: &[],
    };
    lobby.bans(BanOrder::Flush, &[b"flushbans"], &running, &mut |_| None);
    let mut file = String::new();
    for (index, ban) in bans.iter().enumerate() {
        file.push_str(&format!(
            "{} {} {}\n",
            u8::from(ban.exception),
            index,
            ban.subnet
        ));
    }
    lobby.read_bans(file.as_bytes(), &mut |text| {
        let index: usize = std::str::from_utf8(text).ok()?.parse().ok()?;
        Some(Spelled {
            address: bans[index].address,
            text: Vec::new(),
        })
    });
}

/// Runs a stream through one `Lobby`, spoiled by `fault`.
pub fn drive(events: &[Event], fault: u32) -> String {
    let mut out = String::new();
    let mut lobby = Lobby::new();
    let mut setting = Setting::new(false);
    let mut draws = Draws {
        queued: Default::default(),
        total: 0,
    };
    let mut number = 0;
    for event in events {
        match event {
            Event::Set(s) => {
                setting = s.clone();
                seed_bans(&mut lobby, &setting.bans);
            }
            Event::Rand(values) => draws.queued = values.iter().copied().collect(),
            // `SV_DropClient` forgets only for a client that is not a bot.
            Event::Forget(p) if p.kind != KIND_BOT => lobby.forget(*p),
            Event::Forget(_) => {}
            Event::Clear => {
                if fault != 12 {
                    lobby.clear()
                }
            }
            Event::Packet(datagram) => {
                out.push_str(&format!("packet {number}\n"));
                number += 1;
                host(
                    &mut out,
                    &mut lobby,
                    &mut setting,
                    &mut draws,
                    datagram,
                    fault,
                );
            }
        }
    }
    out.push_str("done\n");
    out
}

/// One datagram, answered by the lobby and performed by the host.
fn host(
    out: &mut String,
    lobby: &mut Lobby,
    setting: &mut Setting,
    draws: &mut Draws,
    datagram: &Datagram,
    fault: u32,
) {
    let mut spoiled = Datagram {
        clock: datagram.clock,
        from: datagram.from,
        from_text: datagram.from_text.clone(),
        from_lan: datagram.from_lan && fault != 11,
        bytes: datagram.bytes.clone(),
    };
    if fault == 2 && spoiled.from.kind == peer_kind::IP6 {
        spoiled.from.address[8..].fill(0);
    }
    let mut judged = setting.clone();
    if fault == 3
        && spoiled
            .bytes
            .get(4..11)
            .is_some_and(|w| w.eq_ignore_ascii_case(b"getinfo"))
    {
        judged.hostname.clear();
    }
    if fault == 5 && judged.seats.len() > 1 {
        judged.seats.pop();
    }
    if fault == 10 {
        judged.legacy_protocol = judged.protocol;
    }

    let mut count = 0;
    let answer = {
        let seats = seat_views(&judged);
        let facts = facts(&judged, &seats, &spoiled);
        let mut draw = || {
            count += 1;
            draws.next()
        };
        lobby.packet(
            spoiled.clock,
            &spoiled.from,
            &spoiled.bytes,
            &facts,
            &mut draw,
        )
    };
    if fault == 6
        && answer
            .console
            .iter()
            .any(|l| l.text.starts_with(b"SV_GetChallenge: rate limit exceeded"))
    {
        draws.next();
        draws.next();
        count += 2;
    }

    let from = datagram.from;
    let mut lines: Vec<(bool, Vec<u8>)> = Vec::new();
    let mut effects = Vec::new();
    match answer.act.clone() {
        Act::Drop => {}
        Act::Game { seat, new_port } => {
            if let Some(port) = new_port.filter(|_| fault != 7) {
                setting.seats[seat].peer.port = port;
            }
            effects.push(Effect::Game(seat));
        }
        Act::Reply { to, oob } => {
            for text in oob {
                if fault == 4 && text == b"print\nBad rconpassword.\n" {
                    perform_rcon(&mut effects, &from, b"status");
                } else {
                    effects.push(Effect::Send(to, text));
                }
            }
        }
        Act::Connect(connect) => effects.push(Effect::Connect(connect)),
        Act::Rcon { command } => perform_rcon(&mut effects, &from, &command),
        Act::Authorize(pending) => {
            // The plan's recipe (M2.1): resolve lazily, then ask, or let the
            // client in when the server is unknown or silent.
            let mut server = setting.authorize_server;
            if server.is_none() {
                lines.push((false, format!("Resolving {AUTHORIZE_NAME}\n").into_bytes()));
                server = setting.resolve.map(|p| Peer {
                    port: AUTHORIZE_PORT.to_be(),
                    ..p
                });
                if let Some(Peer {
                    address: [a, b, c, d, ..],
                    ..
                }) = server
                {
                    lines.push((
                        false,
                        format!("{AUTHORIZE_NAME} resolved to {a}.{b}.{c}.{d}:{AUTHORIZE_PORT}\n")
                            .into_bytes(),
                    ));
                }
                if fault != 9 {
                    setting.authorize_server = server;
                }
            }
            let fallback = match server {
                None => {
                    lines.push((false, b"Couldn't resolve auth server address\n".to_vec()));
                    true
                }
                Some(_) if pending.timed_out && fault != 8 => {
                    lines.push((true, b"authorize server timed out\n".to_vec()));
                    true
                }
                Some(server) => {
                    let mut text = b"sending getIpAuthorize for ".to_vec();
                    text.extend_from_slice(&datagram.from_text);
                    text.push(b'\n');
                    lines.push((true, text));
                    effects.push(Effect::Send(server, pending.ask.clone()));
                    false
                }
            };
            if fallback {
                let entry = if fault == 1 {
                    pending.entry ^ 1
                } else {
                    pending.entry
                };
                lobby.authorize_unreached(entry, datagram.clock.server_time);
                effects.push(Effect::Send(from, pending.response.clone()));
            }
        }
    }
    print_answer(out, &answer, &lines, &effects, count);
}

/// `SVC_RemoteCommand`'s redirect: the command runs (driver.c's
/// `Cmd_ExecuteString` prints one line), and the flush sends what it printed.
fn perform_rcon(effects: &mut Vec<Effect>, from: &Peer, command: &[u8]) {
    effects.push(Effect::Exec(command.to_vec()));
    let mut text = b"print\nran ".to_vec();
    text.extend_from_slice(command);
    text.push(b'\n');
    effects.push(Effect::Send(*from, text));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--faults") {
        println!("{}", FAULTS.len());
        return;
    }
    let text = std::fs::read_to_string(&args[1]).expect("stream");
    let fault = args.get(2).map_or(0, |f| f.parse().expect("fault"));
    print!("{}", drive(&read_stream(&text), fault));
}
