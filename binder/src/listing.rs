//! Browser answers, called by `engine/code/server/sv_main.c` (`SVC_Info`,
//! `SVC_Status`). C decides whether to answer at all (single player, flood
//! control), gathers the seats and settings as plain values and sends the
//! text; Rust composes it.
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};

/// `idt3_sv_sitter_t`: one seat.
#[repr(C)]
pub struct CSitter {
    present: i32,
    bot: i32,
    score: i32,
    ping: i32,
    name: *const c_char,
}

/// `idt3_sv_facts_t`: what the short answer describes.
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

/// # Safety
/// `s` is null or a C string living for `'a`.
unsafe fn text<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        unsafe { CStr::from_ptr(s) }.to_bytes()
    }
}

/// # Safety
/// `seats` is valid for `count` entries whose names are null or C strings.
unsafe fn sitters<'a>(seats: *const CSitter, count: i32) -> Vec<server::Sitter<'a>> {
    let count = usize::try_from(count).unwrap_or(0);
    if seats.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { core::slice::from_raw_parts(seats, count) }
        .iter()
        .map(|s| server::Sitter {
            present: s.present != 0,
            bot: s.bot != 0,
            score: s.score,
            ping: s.ping,
            name: unsafe { text(s.name) },
        })
        .collect()
}

/// Copies `src` into `dst` (`size` bytes), cut short and terminated.
///
/// # Safety
/// `dst` is writable for `size` bytes.
unsafe fn put(dst: *mut c_char, size: i32, src: &[u8]) {
    let size = usize::try_from(size).unwrap_or(0);
    if dst.is_null() || size == 0 {
        return;
    }
    let buf = unsafe { core::slice::from_raw_parts_mut(dst.cast::<u8>(), size) };
    let n = src.len().min(size - 1);
    buf[..n].copy_from_slice(&src[..n]);
    buf[n] = 0;
}

/// # Safety
/// See [`idt3_rs_sv_browser_info`].
unsafe fn deliver(
    answer: Option<server::Answer>,
    out: *mut c_char,
    out_size: i32,
    notes: *mut c_char,
    notes_size: i32,
) -> i32 {
    let Some(answer) = answer else {
        return 0;
    };
    unsafe {
        put(out, out_size, &answer.text);
        put(notes, notes_size, &answer.notes);
    }
    1
}

/// The `getinfo` answer into `out`, console lines into `notes`; 0 when
/// there is no answer.
///
/// # Safety
/// `challenge` is a C string; `facts` is valid with null or C string
/// fields; `seats` is valid for `count` entries; `out` and `notes` are
/// writable for their sizes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_browser_info(
    challenge: *const c_char,
    facts: *const CFacts,
    seats: *const CSitter,
    count: i32,
    out: *mut c_char,
    out_size: i32,
    notes: *mut c_char,
    notes_size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BROWSER_INFO);
    let f = unsafe { &*facts };
    let facts = unsafe {
        server::Facts {
            gamename: text(f.gamename),
            protocol: f.protocol,
            hostname: text(f.hostname),
            mapname: text(f.mapname),
            private_seats: f.private_seats,
            gametype: f.gametype,
            pure: f.pure,
            needpass: f.needpass,
            voice: text(f.voice),
            min_ping: f.min_ping,
            max_ping: f.max_ping,
            game: text(f.game),
        }
    };
    let seats = unsafe { sitters(seats, count) };
    let answer = server::answer_getinfo(unsafe { text(challenge) }, &facts, &seats);
    unsafe { deliver(answer, out, out_size, notes, notes_size) }
}

/// The `getstatus` answer into `out`, console lines into `notes`; 0 when
/// there is no answer.
///
/// # Safety
/// `challenge` and `serverinfo` are C strings; `seats` is valid for
/// `count` entries; `out` and `notes` are writable for their sizes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_browser_status(
    challenge: *const c_char,
    serverinfo: *const c_char,
    seats: *const CSitter,
    count: i32,
    out: *mut c_char,
    out_size: i32,
    notes: *mut c_char,
    notes_size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BROWSER_STATUS);
    let seats = unsafe { sitters(seats, count) };
    let answer = server::answer_getstatus(
        unsafe { text(challenge) },
        unsafe { text(serverinfo) },
        &seats,
    );
    unsafe { deliver(answer, out, out_size, notes, notes_size) }
}
