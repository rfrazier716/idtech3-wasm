//! M2.2 scaffold: drives `server::Lobby` with a datagram stream and prints
//! what came out, one line per fact, in the words of driver.c (the
//! reference arms of `sv_main.c`/`sv_client.c` built natively with stubs).
//! check.py builds both and the lines have to be equal.
//!
//! usage: drive STREAM [FAULT]
//! A fault spoils one thing on the way in or out (plan M2.2: at least 8,
//! one of them a draw before the outbound bucket). 0 changes nothing. The
//! do-nothing stand-in is `driver.c` built with `stub.c`, not a fault here.
//!
//! Moves to `harness/checks/connectionless/drive.rs` in M2.2's `[gate]`
//! commit. Signatures are the scaffold; bodies are M2.2's.
use server::Peer;
use server::lobby::{Answer, Clock, Facts, Lobby, Seat};

/// One datagram as the stream gives it.
pub struct Datagram {
    pub clock: Clock,
    pub from: Peer,
    /// `NET_AdrToString(from)`.
    pub from_text: Vec<u8>,
    pub from_lan: bool,
    pub bytes: Vec<u8>,
}

/// The settings and seats every following datagram is judged against,
/// owned, so that `Facts` can borrow them.
pub struct Setting {
    /// `com_protocol->integer` (`Facts::protocol`). Set apart from the
    /// browser facts' protocol, which is `com_legacyprotocol` when that is
    /// above zero (audit A1); the streams cover both equal and 71 vs 68.
    pub protocol: i32,
    // M2.2 adds the rest from the stream: seats (with sitters), browser
    // facts, serverinfo, single player, rcon password, ping limits,
    // reconnect limit, legacy protocol, authorize (standalone, resolved
    // server, game, strict) and the ban list.
}

/// One step of a stream.
pub enum Event {
    /// The settings from here on.
    Set(Setting),
    /// A datagram to answer.
    Packet(Datagram),
    /// The host's authorize fallback for the last `Act::Authorize` (the
    /// stubbed resolver failed or timed out).
    Unreached { server_time: i32 },
    /// `SV_DropClient`'s forget.
    Forget(Peer),
    /// `SV_Shutdown`.
    Clear,
    /// The next values the scripted `rand()` returns, shared with driver.c.
    Rand(Vec<i32>),
}

/// Reads a stream file (format: README.md).
pub fn read_stream(text: &str) -> Vec<Event> {
    let _ = text;
    todo!("M2.2")
}

/// The seat rows of a setting as the lobby reads them, built per datagram
/// by the caller (amendment D1: `Seat` borrows its sitter's name, so an
/// owned `Setting` cannot lend `&[Seat]` itself; C fills the same list per
/// call from live memory).
pub fn seat_views(setting: &Setting) -> Vec<Seat<'_>> {
    let _ = setting;
    todo!("M2.2")
}

/// The `Facts` a setting describes for one datagram, over the seat rows
/// `seat_views` built (amendment D1).
pub fn facts<'a>(setting: &'a Setting, seats: &'a [Seat<'a>], datagram: &'a Datagram) -> Facts<'a> {
    let _ = (setting, seats, datagram);
    todo!("M2.2")
}

/// Prints one answer as driver.c prints the same handling: every console
/// line with its developer flag, every out-of-band payload with its
/// destination, the act, seat and port fix-ups, and the number of draws.
pub fn print_answer(out: &mut String, answer: &Answer, draws: usize) {
    let _ = (out, answer, draws);
    todo!("M2.2")
}

/// Runs a stream through one `Lobby`, spoiled by `fault`.
pub fn drive(events: &[Event], fault: u32) -> String {
    let _ = (events, fault, Lobby::new);
    todo!("M2.2")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("stream");
    let fault = args.get(2).map_or(0, |f| f.parse().expect("fault"));
    print!("{}", drive(&read_stream(&text), fault));
}
