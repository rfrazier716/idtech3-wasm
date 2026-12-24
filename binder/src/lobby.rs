//! The connectionless lobby, called by `engine/code/server/sv_main.c`
//! (`SV_PacketEvent`), `sv_client.c` (the authorize fallback,
//! `SV_DropClient`), `sv_init.c` (`SV_Shutdown`) and `sv_ccmds.c` (the ban
//! commands). Removed by 7.1 Server host.
//!
//! Rust answers a whole datagram (`server::Lobby::packet`): C fills the
//! facts as plain values, reads the clock once, and **performs** what comes
//! back (prints, sends, runs rcon under a redirect, continues a connect).
//!
//! The answer crosses as spans into one arena that C owns: every text is
//! written NUL-terminated at `arena[start..end]` (`arena[end]` is the NUL,
//! the next text starts after it), so C can hand `arena + start` to
//! `Com_Printf`/`NET_OutOfBandPrint` directly. If the answer does not fit,
//! nothing is written and [`TOO_SMALL`] is returned; C sizes the storage
//! above the largest answer (the test `largest_answer_fits_the_host_storage`
//! in `rust/server/src/lobby.rs` pins the numbers).
//!
//! The ban list lives in the `Lobby` (M2.4): the operator ban commands are
//! one entry, [`idt3_rs_sv_lobby_bans`], and the connect ban test reads the
//! same list inside `Lobby::packet`.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::slice;

use server::lobby::{
    Act, Answer, Authorize, BanFacts, BanFile, BanOrder, BanSeat, Bans, Clock, Facts, Seat, Spelled,
};
use server::{Address, Family, Lobby, Peer, Sitter};

/// An address as C hands it over (`idt3_sv_peer_t` in `server.h`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct CPeer {
    pub(crate) kind: i32,
    pub(crate) address: [u8; 16],
    pub(crate) port: i32,
    pub(crate) scope: u32,
}

impl CPeer {
    pub(crate) fn from_parts(kind: i32, bytes: [u8; 16], port: i32, scope: u32) -> Self {
        CPeer {
            kind,
            address: bytes,
            port,
            scope,
        }
    }

    pub(crate) fn peer(&self) -> Peer {
        Peer {
            kind: u8::try_from(self.kind).unwrap_or(0),
            address: self.address,
            port: self.port as u16,
            scope: self.scope,
        }
    }

    pub(crate) fn of(peer: &Peer) -> Self {
        CPeer {
            kind: i32::from(peer.kind),
            address: peer.address,
            port: i32::from(peer.port),
            scope: peer.scope,
        }
    }
}

/// `idt3_sv_sitter_t`: one seat as a browser sees it.
#[repr(C)]
pub struct CSitter {
    present: i32,
    bot: i32,
    score: i32,
    ping: i32,
    name: *const c_char,
}

/// `idt3_sv_facts_t`: what the short browser answer describes.
#[repr(C)]
pub struct CFacts {
    gamename: *const c_char,
    protocol: i32,
    hostname: *const c_char,
    mapname: *const c_char,
    private_seats: i32,
    gametype: i32,
    pure: i32,
    needpass: i32,
    voice: *const c_char,
    min_ping: i32,
    max_ping: i32,
    game: *const c_char,
}

/// `idt3_sv_lobby_seat_t`: one seat (`server::lobby::Seat`).
#[repr(C)]
pub struct CSeat {
    /// `cl->state != CS_FREE`.
    in_use: i32,
    /// `cl->netchan.qport`.
    qport: i32,
    /// `cl->lastConnectTime` (E3).
    last_connect_time: i32,
    /// `cl->netchan.remoteAddress`.
    peer: CPeer,
    /// What a browser sees of the seat.
    sitter: CSitter,
}

/// `idt3_sv_lobby_authorize_t` (`server::lobby::Authorize`). Absent in a
/// STANDALONE build: `present` is 0.
#[repr(C)]
pub struct CAuthorize {
    present: i32,
    /// `com_standalone->integer != 0`.
    standalone: i32,
    /// `svs.authorizeAddress.type != NA_BAD`; `server` is read only then.
    resolved: i32,
    server: CPeer,
    /// `fs_game`, or `BASEGAME` when empty.
    game: *const c_char,
    /// `sv_strictAuth->string`.
    strict: *const c_char,
}

/// `idt3_sv_lobby_facts_t` (`server::lobby::Facts`). Every pointer lives
/// for the call.
#[repr(C)]
pub struct CLobbyFacts {
    seats: *const CSeat,
    /// `sv_maxclients->integer`.
    seat_count: i32,
    browser: CFacts,
    /// `Cvar_InfoString(CVAR_SERVERINFO)`.
    serverinfo: *const c_char,
    single_player: i32,
    /// `sv_rconPassword->string`.
    rcon_password: *const c_char,
    min_ping: f32,
    max_ping: f32,
    reconnect_limit: i32,
    /// `com_protocol->integer`; not `browser.protocol` (audit A1).
    protocol: i32,
    legacy_protocol: i32,
    /// `NET_AdrToString(from)` (E7).
    from_text: *const c_char,
    /// `Sys_IsLANAddress(from)` (E6b).
    from_lan: i32,
    authorize: CAuthorize,
}

/// Span kinds: what C does with `arena[start..end]`.
pub mod span {
    /// `Com_Printf`.
    pub const NOTE: i32 = 0;
    /// `Com_DPrintf`.
    pub const DEVELOPER: i32 = 1;
    /// `NET_OutOfBandPrint` to `CAnswer::to` (`Act::Reply`).
    pub const OOB: i32 = 2;
    /// `Act::Connect`'s userinfo.
    pub const USERINFO: i32 = 3;
    /// `Act::Rcon`'s command.
    pub const COMMAND: i32 = 4;
    /// `Pending::ask`, for the authorize server.
    pub const ASK: i32 = 5;
    /// `Pending::response`, for the fallback.
    pub const RESPONSE: i32 = 6;
    /// `BanFile::Write`'s text.
    pub const BAN_FILE: i32 = 7;
}

/// `idt3_sv_span_t`.
#[repr(C)]
pub struct CSpan {
    kind: i32,
    start: i32,
    end: i32,
}

/// `idt3_sv_text_t`: storage C owns, filled by Rust. Lines come first in
/// console order, then the act's texts.
#[repr(C)]
pub struct CText {
    arena: *mut u8,
    arena_size: i32,
    spans: *mut CSpan,
    span_cap: i32,
    /// Written: spans used.
    span_count: i32,
}

/// `CAnswer::act` values, one per `server::lobby::Act` arm.
pub mod act {
    pub const DROP: i32 = 0;
    pub const GAME: i32 = 1;
    pub const REPLY: i32 = 2;
    pub const CONNECT: i32 = 3;
    pub const RCON: i32 = 4;
    pub const AUTHORIZE: i32 = 5;
}

/// `idt3_sv_lobby_answer_t`: one `server::lobby::Answer`. C prints the
/// `NOTE`/`DEVELOPER` spans in order, then performs `act`.
#[repr(C)]
pub struct CAnswer {
    text: CText,
    act: i32,
    /// `GAME`: the seat, and the port it takes (-1 keeps its own).
    seat: i32,
    new_port: i32,
    /// `REPLY`: where the `OOB` spans go.
    to: CPeer,
    /// `CONNECT` (with the `USERINFO` span).
    qport: i32,
    challenge: i32,
    compat: i32,
    /// `AUTHORIZE` (with the `ASK` and `RESPONSE` spans).
    entry: i32,
    number: i32,
    theirs: i32,
    timed_out: i32,
}

/// Returned when the answer did not fit C's storage; C performs nothing.
pub const TOO_SMALL: i32 = -1;

/// Creates the lobby. C holds it for the process (`SV_Lobby()` in
/// `sv_client.c`). Scaffold S1: the guardrails forbid `static mut` and
/// interior-mutable statics, so C holds the pointer, as for every other
/// binder-owned state, and this is a seam.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_lobby_new() -> *mut Lobby {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_LOBBY_NEW);
    Box::into_raw(Box::new(Lobby::new()))
}

/// Answers one datagram (`server::Lobby::packet`). `data[..cursize]` is the
/// datagram; `now` is one `Sys_Milliseconds()` (E9); `server_time` is
/// `svs.time`. The draw is [`draw`]. Returns 0, or [`TOO_SMALL`].
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`; `data` is readable for
/// `cursize` bytes; `from`, `facts` and `out` are valid, and `facts`'
/// pointers are null or valid for the call; `out`'s storage is writable for
/// its sizes.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_lobby_packet(
    lobby: *mut Lobby,
    data: *const u8,
    cursize: i32,
    now: i32,
    server_time: i32,
    from: *const CPeer,
    facts: *const CLobbyFacts,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_LOBBY_PACKET);
    let (lobby, from, c, out) = unsafe { (&mut *lobby, (*from).peer(), &*facts, &mut *out) };
    let received = match usize::try_from(cursize) {
        Ok(n) if n > 0 && !data.is_null() => unsafe { slice::from_raw_parts(data, n) },
        _ => &[],
    };
    let seats = unsafe { seats(c) };
    let judged = unsafe { self::facts(c, &seats) };
    let clock = Clock {
        ms: now,
        server_time,
    };
    let answer = lobby.packet(clock, &from, received, &judged, &mut draw);
    unsafe { deliver(&answer, out) }
}

/// Forgets the challenges at `SV_Shutdown` (`Lobby::clear`; the buckets
/// survive, E4).
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_lobby_clear(lobby: *mut Lobby) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_LOBBY_CLEAR);
    unsafe { (*lobby).clear() }
}

/// The authorize fallback (`Lobby::authorize_unreached`). Re-pointed
/// `idt3_rs_sv_challenge_answered`: the book argument becomes the lobby.
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_answered(lobby: *mut Lobby, entry: i32, now: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_ANSWERED);
    if let Ok(entry) = usize::try_from(entry) {
        unsafe { (*lobby).authorize_unreached(entry, now) }
    }
}

/// `SV_DropClient`'s forget (`Lobby::forget`). Re-pointed
/// `idt3_rs_sv_challenge_forget`.
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`; `peer` is valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_forget(lobby: *mut Lobby, peer: *const CPeer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_FORGET);
    unsafe { (*lobby).forget((*peer).peer()) }
}

unsafe extern "C" {
    /// `rand()` (`renderergl2/tr_rust.c`), the existing rust-to-c seam
    /// (E1): only its `callers` grow.
    fn idt3_c_ref_rand() -> i32;
}

/// The draw `Lobby::packet` is given (E1).
fn draw() -> i32 {
    unsafe { idt3_c_ref_rand() }
}

/// # Safety
/// `s` is null or a C string living for `'a`.
unsafe fn text<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        unsafe { CStr::from_ptr(s) }.to_bytes()
    }
}

/// The seats C described, borrowing its strings.
///
/// # Safety
/// As [`idt3_rs_sv_lobby_packet`]'s `facts`.
unsafe fn seats<'a>(facts: &'a CLobbyFacts) -> Vec<Seat<'a>> {
    let count = usize::try_from(facts.seat_count).unwrap_or(0);
    if facts.seats.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { slice::from_raw_parts(facts.seats, count) }
        .iter()
        .map(|s| Seat {
            in_use: s.in_use != 0,
            peer: s.peer.peer(),
            qport: s.qport,
            last_connect_time: s.last_connect_time,
            sitter: Sitter {
                present: s.sitter.present != 0,
                bot: s.sitter.bot != 0,
                score: s.sitter.score,
                ping: s.sitter.ping,
                name: unsafe { text(s.sitter.name) },
            },
        })
        .collect()
}

/// `Facts` over C's values and the seats read by [`seats`].
///
/// # Safety
/// As [`idt3_rs_sv_lobby_packet`]'s `facts`.
unsafe fn facts<'a>(c: &'a CLobbyFacts, seats: &'a [Seat<'a>]) -> Facts<'a> {
    let b = &c.browser;
    let a = &c.authorize;
    unsafe {
        Facts {
            seats,
            browser: server::Facts {
                gamename: text(b.gamename),
                protocol: b.protocol,
                hostname: text(b.hostname),
                mapname: text(b.mapname),
                private_seats: b.private_seats,
                gametype: b.gametype,
                pure: b.pure,
                needpass: b.needpass,
                voice: text(b.voice),
                min_ping: b.min_ping,
                max_ping: b.max_ping,
                game: text(b.game),
            },
            serverinfo: text(c.serverinfo),
            single_player: c.single_player != 0,
            rcon_password: text(c.rcon_password),
            min_ping: c.min_ping,
            max_ping: c.max_ping,
            reconnect_limit: c.reconnect_limit,
            protocol: c.protocol,
            legacy_protocol: c.legacy_protocol,
            from_text: text(c.from_text),
            from_lan: c.from_lan != 0,
            authorize: (a.present != 0).then(|| Authorize {
                standalone: a.standalone != 0,
                server: (a.resolved != 0).then(|| a.server.peer()),
                game: text(a.game),
                strict: text(a.strict),
            }),
        }
    }
}

/// Appends texts to C's arena, each NUL-terminated, one span apiece.
struct Writer<'a> {
    text: &'a mut CText,
    used: usize,
    spans: usize,
}

impl Writer<'_> {
    /// Writes `bytes` as one span of `kind`; false if it does not fit.
    ///
    /// # Safety
    /// `text`'s storage is writable for its sizes.
    unsafe fn put(&mut self, kind: i32, bytes: &[u8]) -> bool {
        let room = usize::try_from(self.text.arena_size).unwrap_or(0);
        let cap = usize::try_from(self.text.span_cap).unwrap_or(0);
        let end = self.used + bytes.len();
        if self.spans >= cap || end + 1 > room || end > i32::MAX as usize {
            return false;
        }
        unsafe {
            let at = self.text.arena.add(self.used);
            at.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            *self.text.arena.add(end) = 0;
            *self.text.spans.add(self.spans) = CSpan {
                kind,
                start: self.used as i32,
                end: end as i32,
            };
        }
        self.used = end + 1;
        self.spans += 1;
        true
    }
}

/// Writes `answer` into C's storage; [`TOO_SMALL`] if it does not fit.
///
/// # Safety
/// `out`'s storage is writable for its sizes.
unsafe fn deliver(answer: &Answer, out: &mut CAnswer) -> i32 {
    out.act = act::DROP;
    out.seat = -1;
    out.new_port = -1;
    out.to = CPeer::default();
    out.qport = 0;
    out.challenge = 0;
    out.compat = 0;
    out.entry = 0;
    out.number = 0;
    out.theirs = 0;
    out.timed_out = 0;
    out.text.span_count = 0;

    let mut w = Writer {
        text: &mut out.text,
        used: 0,
        spans: 0,
    };
    let mut fits = true;
    for line in &answer.console {
        let kind = if line.developer {
            span::DEVELOPER
        } else {
            span::NOTE
        };
        fits &= unsafe { w.put(kind, &line.text) };
    }
    match &answer.act {
        Act::Drop => {}
        Act::Game { seat, new_port } => {
            out.act = act::GAME;
            out.seat = i32::try_from(*seat).unwrap_or(-1);
            out.new_port = new_port.map_or(-1, i32::from);
        }
        Act::Reply { to, oob } => {
            out.act = act::REPLY;
            out.to = CPeer::of(to);
            for payload in oob {
                fits &= unsafe { w.put(span::OOB, payload) };
            }
        }
        Act::Connect(connect) => {
            out.act = act::CONNECT;
            out.qport = connect.qport;
            out.challenge = connect.challenge;
            out.compat = i32::from(connect.compat);
            fits &= unsafe { w.put(span::USERINFO, &connect.userinfo) };
        }
        Act::Rcon { command } => {
            out.act = act::RCON;
            fits &= unsafe { w.put(span::COMMAND, command) };
        }
        Act::Authorize(pending) => {
            out.act = act::AUTHORIZE;
            out.entry = i32::try_from(pending.entry).unwrap_or(-1);
            out.number = pending.number;
            out.theirs = pending.theirs;
            out.timed_out = i32::from(pending.timed_out);
            fits &= unsafe { w.put(span::ASK, &pending.ask) };
            fits &= unsafe { w.put(span::RESPONSE, &pending.response) };
        }
    }
    if !fits {
        out.act = act::DROP;
        out.text.span_count = 0;
        return TOO_SMALL;
    }
    out.text.span_count = w.spans as i32;
    0
}

// ---------------------------------------------------------------------------
// The ban commands (M2.4).
// ---------------------------------------------------------------------------

/// `order` values for [`idt3_rs_sv_lobby_bans`]: one per
/// `server::lobby::BanOrder`, and `READ`, the second half of `rehashbans`.
pub mod order {
    pub const REHASH: i32 = 0;
    pub const LIST: i32 = 1;
    pub const BAN_ADDR: i32 = 2;
    pub const EXCEPT_ADDR: i32 = 3;
    pub const BAN_DEL: i32 = 4;
    pub const EXCEPT_DEL: i32 = 5;
    pub const FLUSH: i32 = 6;
    /// `file[..file_len]` is the ban file C read after `REHASH` asked.
    pub const READ: i32 = 7;
}

/// `CBans::file` values (`server::lobby::BanFile`).
pub mod ban_file {
    pub const NONE: i32 = 0;
    /// Read the ban file and call again with `order::READ`.
    pub const READ: i32 = 1;
    /// Write the `BAN_FILE` span over the ban file.
    pub const WRITE: i32 = 2;
}

/// `NET_ADDRSTRMAXLEN`.
pub const ADDRESS_TEXT: usize = 48;

/// `idt3_sv_spelled_t`: an address C read and spells (`Spelled`, E7).
/// `family`: 0 other, 1 loopback, 2 IPv4, 3 IPv6.
#[repr(C)]
pub struct CSpelled {
    family: i32,
    bytes: [u8; 16],
    /// `NET_AdrToString`, NUL-terminated.
    text: [u8; ADDRESS_TEXT],
}

/// `idt3_sv_ban_seat_t` (`server::lobby::BanSeat`).
#[repr(C)]
pub struct CBanSeat {
    in_use: i32,
    address: CSpelled,
}

/// `idt3_sv_ban_facts_t` (`server::lobby::BanFacts`).
#[repr(C)]
pub struct CBanFacts {
    running: i32,
    ban_file: i32,
    seats: *const CBanSeat,
    seat_count: i32,
}

/// `idt3_sv_bans_t`: one `server::lobby::Bans`. C prints the
/// `NOTE`/`DEVELOPER` spans in order, then does `file`.
#[repr(C)]
pub struct CBans {
    text: CText,
    file: i32,
}

/// Runs one ban command (`Lobby::bans`), or reads the ban file back
/// (`order::READ`, `Lobby::read_bans`). `argv` is `Cmd_Argv(0..argc)`.
/// Returns 0, or [`TOO_SMALL`] (the list changed but C cannot be told what
/// to print; C sizes its storage above the largest answer).
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`; `argv` holds `argc` C
/// strings; `facts` and `out` are valid; `file` is readable for `file_len`
/// bytes when `order` is `READ`.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_lobby_bans(
    lobby: *mut Lobby,
    order: i32,
    argv: *const *const c_char,
    argc: i32,
    facts: *const CBanFacts,
    file: *const u8,
    file_len: i32,
    out: *mut CBans,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_LOBBY_BANS);
    let (lobby, out) = unsafe { (&mut *lobby, &mut *out) };
    out.text.span_count = 0;
    out.file = ban_file::NONE;
    if order == order::READ {
        let text = match usize::try_from(file_len) {
            Ok(n) if n > 0 && !file.is_null() => unsafe { slice::from_raw_parts(file, n) },
            _ => &[],
        };
        lobby.read_bans(text, &mut spell);
        return 0;
    }
    let order = match order {
        order::REHASH => BanOrder::Rehash,
        order::LIST => BanOrder::List,
        order::BAN_ADDR => BanOrder::Add { exception: false },
        order::EXCEPT_ADDR => BanOrder::Add { exception: true },
        order::BAN_DEL => BanOrder::Delete { exception: false },
        order::EXCEPT_DEL => BanOrder::Delete { exception: true },
        order::FLUSH => BanOrder::Flush,
        _ => return 0,
    };
    let words: Vec<&[u8]> = match usize::try_from(argc) {
        Ok(n) if n > 0 && !argv.is_null() => unsafe { slice::from_raw_parts(argv, n) }
            .iter()
            .map(|&word| unsafe { text(word) })
            .collect(),
        _ => Vec::new(),
    };
    let c = unsafe { &*facts };
    let seats = unsafe { ban_seats(c) };
    let judged = BanFacts {
        running: c.running != 0,
        ban_file: c.ban_file != 0,
        seats: &seats,
    };
    let bans = lobby.bans(order, &words, &judged, &mut spell);
    unsafe { deliver_bans(&bans, out) }
}

unsafe extern "C" {
    /// `NET_StringToAdr(text, &adr, NA_UNSPEC)` then `NET_AdrToString(adr)`
    /// (`sv_ccmds.c`). Returns 0 when the text does not read. A rust-to-c
    /// seam, `removed_by = "7.2 Client host and network channel"`; cannot
    /// raise (`Sys_StringToSockaddr` only prints on failure).
    fn idt3_c_sv_spell(text: *const c_char, out: *mut CSpelled) -> i32;
}

/// The address an `idt3_sv_spelled_t` holds.
fn address_of(c: &CSpelled) -> Address {
    let family = match c.family {
        1 => Family::Loopback,
        2 => Family::V4,
        3 => Family::V6,
        _ => Family::Other,
    };
    Address {
        family,
        bytes: c.bytes,
    }
}

/// The NUL-terminated text of a fixed buffer.
fn spelling(buffer: &[u8; ADDRESS_TEXT]) -> &[u8] {
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(ADDRESS_TEXT);
    &buffer[..end]
}

/// The resolver `Lobby::bans` is given, over [`idt3_c_sv_spell`].
pub(crate) fn spell(text: &[u8]) -> Option<Spelled> {
    let mut c_text = Vec::with_capacity(text.len() + 1);
    c_text.extend_from_slice(text);
    c_text.push(0);
    let mut spelled = CSpelled {
        family: 0,
        bytes: [0; 16],
        text: [0; ADDRESS_TEXT],
    };
    let read = unsafe { idt3_c_sv_spell(c_text.as_ptr().cast(), &mut spelled) };
    (read != 0).then(|| Spelled {
        address: address_of(&spelled),
        text: spelling(&spelled.text).to_vec(),
    })
}

/// The seats C described for `banaddr <clientnum>`.
///
/// # Safety
/// As [`idt3_rs_sv_lobby_bans`]'s `facts`.
unsafe fn ban_seats(facts: &CBanFacts) -> Vec<BanSeat<'_>> {
    let count = usize::try_from(facts.seat_count).unwrap_or(0);
    if facts.seats.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { slice::from_raw_parts(facts.seats, count) }
        .iter()
        .map(|seat| BanSeat {
            in_use: seat.in_use != 0,
            address: address_of(&seat.address),
            text: spelling(&seat.address.text),
        })
        .collect()
}

/// Writes `bans` into C's storage; [`TOO_SMALL`] if it does not fit.
///
/// # Safety
/// `out`'s storage is writable for its sizes.
unsafe fn deliver_bans(bans: &Bans, out: &mut CBans) -> i32 {
    out.file = ban_file::NONE;
    out.text.span_count = 0;
    let mut w = Writer {
        text: &mut out.text,
        used: 0,
        spans: 0,
    };
    let mut fits = true;
    for line in &bans.console {
        let kind = if line.developer {
            span::DEVELOPER
        } else {
            span::NOTE
        };
        fits &= unsafe { w.put(kind, &line.text) };
    }
    let file = match &bans.file {
        None => ban_file::NONE,
        Some(BanFile::Read) => ban_file::READ,
        Some(BanFile::Write(text)) => {
            fits &= unsafe { w.put(span::BAN_FILE, text) };
            ban_file::WRITE
        }
    };
    if !fits {
        return TOO_SMALL;
    }
    out.text.span_count = w.spans as i32;
    out.file = file;
    0
}
