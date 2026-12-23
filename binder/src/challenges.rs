//! The challenge book, called by `engine/code/server/sv_client.c`
//! (`SV_GetChallenge`, `SV_DirectConnect`, `SV_AuthorizeIpPacket`,
//! `SV_DropClient`) and `sv_init.c` (`SV_Shutdown`). Rust keeps the entries
//! and decides which one a request takes and whether a connect is let in;
//! C keeps the gates before a request (single player, flood, game name),
//! the random numbers, the authorize server and the prints.
use alloc::boxed::Box;

use server::{Admission, Challenges, Peer, PingLimits};

/// An address as C hands it over (`idt3_sv_peer_t` in `server.h`).
#[repr(C)]
pub struct CPeer {
    kind: i32,
    address: [u8; 16],
    port: i32,
    scope: u32,
}

impl CPeer {
    pub(crate) fn peer(&self) -> Peer {
        Peer {
            kind: u8::try_from(self.kind).unwrap_or(0),
            address: self.address,
            port: self.port as u16,
            scope: self.scope,
        }
    }
}

/// Creates the book, every entry unused. C holds it for the process.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_challenges_new() -> *mut Challenges {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGES_NEW);
    Box::into_raw(Box::new(Challenges::new()))
}

/// Forgets every entry.
///
/// # Safety
/// `book` came from `idt3_rs_sv_challenges_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenges_clear(book: *mut Challenges) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGES_CLEAR);
    unsafe { (*book).clear() }
}

/// `peer` asks at `now`, sending `theirs`; `fresh` is the random part of
/// its number. Writes the number and the earliest time the address asked
/// before (`INT_MAX` if never); returns the entry taken.
///
/// # Safety
/// `book` came from `idt3_rs_sv_challenges_new`; the pointers are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_issue(
    book: *mut Challenges,
    peer: *const CPeer,
    theirs: i32,
    fresh: i32,
    now: i32,
    number: *mut i32,
    waiting_since: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_ISSUE);
    let issued = unsafe { (*book).issue((*peer).peer(), theirs, fresh, now) };
    unsafe {
        *number = issued.number;
        *waiting_since = issued.waiting_since;
    }
    issued.entry as i32
}

/// The number in `entry` was sent to its peer at `now`.
///
/// # Safety
/// `book` came from `idt3_rs_sv_challenges_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_answered(
    book: *mut Challenges,
    entry: i32,
    now: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_ANSWERED);
    if let Ok(entry) = usize::try_from(entry) {
        unsafe { (*book).answered(entry, now) }
    }
}

/// `peer` connects at `now` quoting `number`. Returns 0 unknown, 1 refused
/// before (say nothing), 2 ping too low, 3 ping too high, 4 let in; for 2
/// to 4 writes the entry and the ping.
///
/// # Safety
/// `book` came from `idt3_rs_sv_challenges_new`; the pointers are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_admit(
    book: *mut Challenges,
    peer: *const CPeer,
    number: i32,
    now: i32,
    lan: i32,
    min_ping: f32,
    max_ping: f32,
    entry: *mut i32,
    ping: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_ADMIT);
    let limits = PingLimits {
        lan: lan != 0,
        min: min_ping,
        max: max_ping,
    };
    let (code, (e, p)) = match unsafe { (*book).admit((*peer).peer(), number, now, limits) } {
        Admission::Unknown => return 0,
        Admission::Refused => return 1,
        Admission::TooLow(e, p) => (2, (e, p)),
        Admission::TooHigh(e, p) => (3, (e, p)),
        Admission::Admitted(e, p) => (4, (e, p)),
    };
    unsafe {
        *entry = e as i32;
        *ping = p;
    }
    code
}

/// The authorize server answered about `number` at `now`. Returns 0 if no
/// entry holds it; else 1, writing the entry's peer and the number its
/// peer sent, and forgetting the entry unless `keep`.
///
/// # Safety
/// `book` came from `idt3_rs_sv_challenges_new`; the pointers are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_authorized(
    book: *mut Challenges,
    number: i32,
    now: i32,
    keep: i32,
    peer: *mut CPeer,
    theirs: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_AUTHORIZED);
    let Some(ticket) = (unsafe { (*book).authorized(number, now, keep != 0) }) else {
        return 0;
    };
    unsafe {
        *peer = CPeer {
            kind: i32::from(ticket.peer.kind),
            address: ticket.peer.address,
            port: i32::from(ticket.peer.port),
            scope: ticket.peer.scope,
        };
        *theirs = ticket.theirs;
    }
    1
}

/// A client from `peer` left: its first entry is freed.
///
/// # Safety
/// `book` came from `idt3_rs_sv_challenges_new`; `peer` is valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_challenge_forget(book: *mut Challenges, peer: *const CPeer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHALLENGE_FORGET);
    unsafe { (*book).forget((*peer).peer()) }
}
