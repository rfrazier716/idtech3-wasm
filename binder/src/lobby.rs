//! The connectionless lobby, called by `engine/code/server/sv_main.c`
//! (`SV_PacketEvent`, `SV_ConnectionlessPacket`), `sv_client.c`
//! (`SV_GetChallenge`'s authorize fallback, `SV_DropClient`), `sv_init.c`
//! (`SV_Shutdown`) and, from M2.4, `sv_ccmds.c` (the ban commands).
//! Removed by 7.1 Server host.
//!
//! **Scaffold (M2.3/M2.4).** Every function here has its binding signature
//! and a `todo!()` body. None is exported yet, and the `idt3_rs_*` entries
//! keep the Rust ABI until then (`tools/gen-rewrite-stats.py --check`, run
//! by sanity, fails on any `extern "C" fn idt3_rs_*` without a `seams.toml`
//! entry). The slice that fills a body adds `#[unsafe(no_mangle)]` and
//! `extern "C"`, its `seams.toml` entry, the stats guard (run
//! `tools/gen-rewrite-stats.py`) and the C mirror of the `repr(C)` types in
//! `server.h`, in the same commit. Nothing else about the signature changes. M2.3 folds
//! `route.rs`, `flood.rs`, `challenges.rs`, `listing.rs` and `rcon.rs` into
//! this file; M2.4 folds `bans.rs`. A signature that cannot carry what C
//! does is an interface defect: escalate (plan §2.4), do not contort it.
//!
//! The answer crosses as spans into one arena that C owns: every text is
//! written NUL-terminated at `arena[start..end]`, so C can hand
//! `arena + start` to `Com_Printf`/`NET_OutOfBandPrint` directly.
#![allow(dead_code)] // scaffold: exported by M2.3/M2.4

use alloc::vec::Vec;
use core::ffi::c_char;

use server::Lobby;
use server::lobby::{Answer, BanSeat, Bans, Facts, Seat, Spelled};

use crate::bans::Record;
use crate::challenges::CPeer;
use crate::listing::{CFacts, CSitter};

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
    /// `serverBans` as `SV_BanRecord` flattens them; M2.4 removes these two.
    bans: *const Record,
    ban_count: i32,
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
/// `sv_main.c`). Scaffold S1: the guardrails forbid `static mut` and
/// interior-mutable statics, so C holds the pointer, as for every other
/// binder-owned state, and this is a seam.
pub fn idt3_rs_sv_lobby_new() -> *mut Lobby {
    todo!("M2.3: Box::into_raw(Box::new(Lobby::new()))")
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
pub unsafe fn idt3_rs_sv_lobby_packet(
    lobby: *mut Lobby,
    data: *const u8,
    cursize: i32,
    now: i32,
    server_time: i32,
    from: *const CPeer,
    facts: *const CLobbyFacts,
    out: *mut CAnswer,
) -> i32 {
    let _ = (lobby, data, cursize, now, server_time, from, facts, out);
    todo!("M2.3: Lobby::packet")
}

/// Forgets the challenges at `SV_Shutdown` (`Lobby::clear`; the buckets
/// survive, E4).
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`.
pub unsafe fn idt3_rs_sv_lobby_clear(lobby: *mut Lobby) {
    let _ = lobby;
    todo!("M2.3: Lobby::clear")
}

/// The authorize fallback (`Lobby::authorize_unreached`). Re-pointed
/// `idt3_rs_sv_challenge_answered`: the book argument becomes the lobby.
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`.
pub unsafe fn idt3_rs_sv_challenge_answered(lobby: *mut Lobby, entry: i32, now: i32) {
    let _ = (lobby, entry, now);
    todo!("M2.3: Lobby::authorize_unreached")
}

/// `SV_DropClient`'s forget (`Lobby::forget`). Re-pointed
/// `idt3_rs_sv_challenge_forget`.
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`; `peer` is valid.
pub unsafe fn idt3_rs_sv_challenge_forget(lobby: *mut Lobby, peer: *const CPeer) {
    let _ = (lobby, peer);
    todo!("M2.3: Lobby::forget")
}

unsafe extern "C" {
    /// `rand()` (`renderergl2/tr_rust.c`), the existing rust-to-c seam
    /// (E1): only its `callers` grow.
    fn idt3_c_ref_rand() -> i32;
}

/// The draw `Lobby::packet` is given (E1).
fn draw() -> i32 {
    todo!("M2.3: unsafe {{ idt3_c_ref_rand() }}")
}

/// The seats C described, borrowing its strings.
///
/// # Safety
/// As [`idt3_rs_sv_lobby_packet`]'s `facts`.
unsafe fn seats<'a>(facts: &'a CLobbyFacts) -> Vec<Seat<'a>> {
    let _ = facts;
    todo!("M2.3")
}

/// `Facts` over C's values and the seats read by [`seats`].
///
/// # Safety
/// As [`idt3_rs_sv_lobby_packet`]'s `facts`.
unsafe fn facts<'a>(c: &'a CLobbyFacts, seats: &'a [Seat<'a>]) -> Facts<'a> {
    let _ = (c, seats);
    todo!("M2.3")
}

/// Writes `answer` into C's storage; [`TOO_SMALL`] if it does not fit.
///
/// # Safety
/// `out`'s storage is writable for its sizes.
unsafe fn deliver(answer: &Answer, out: &mut CAnswer) -> i32 {
    let _ = (answer, out);
    todo!("M2.3")
}

// ---------------------------------------------------------------------------
// M2.4: the ban commands.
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
/// `family` as in [`Record`]: 0 other, 1 loopback, 2 IPv4, 3 IPv6.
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
/// Returns 0, or [`TOO_SMALL`].
///
/// # Safety
/// `lobby` came from `idt3_rs_sv_lobby_new`; `argv` holds `argc` C
/// strings; `facts` and `out` are valid; `file` is readable for `file_len`
/// bytes when `order` is `READ`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn idt3_rs_sv_lobby_bans(
    lobby: *mut Lobby,
    order: i32,
    argv: *const *const c_char,
    argc: i32,
    facts: *const CBanFacts,
    file: *const u8,
    file_len: i32,
    out: *mut CBans,
) -> i32 {
    let _ = (lobby, order, argv, argc, facts, file, file_len, out);
    todo!("M2.4: Lobby::bans / Lobby::read_bans")
}

unsafe extern "C" {
    /// `NET_StringToAdr(text, &adr, NA_UNSPEC)` then `NET_AdrToString(adr)`
    /// (`sv_ccmds.c`, M2.4). Returns 0 when the text does not read. A new
    /// rust-to-c seam, `removed_by = "7.2 Client host and network channel"`;
    /// cannot raise (`Sys_StringToSockaddr` only prints on failure).
    /// Scaffold S3.
    fn idt3_c_sv_spell(text: *const c_char, out: *mut CSpelled) -> i32;
}

/// The resolver `Lobby::bans` is given, over [`idt3_c_sv_spell`].
fn spell(text: &[u8]) -> Option<Spelled> {
    let _ = text;
    todo!("M2.4: idt3_c_sv_spell")
}

/// The seats C described for `banaddr <clientnum>`.
///
/// # Safety
/// As [`idt3_rs_sv_lobby_bans`]'s `facts`.
unsafe fn ban_seats(facts: &CBanFacts) -> Vec<BanSeat<'_>> {
    let _ = facts;
    todo!("M2.4")
}

/// Writes `bans` into C's storage; [`TOO_SMALL`] if it does not fit.
///
/// # Safety
/// `out`'s storage is writable for its sizes.
unsafe fn deliver_bans(bans: &Bans, out: &mut CBans) -> i32 {
    let _ = (bans, out);
    todo!("M2.4")
}
