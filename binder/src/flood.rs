//! The flood book, called by `engine/code/server/sv_main.c`
//! (`SVC_RateLimitAddress`). Rust keeps every address's bucket and decides
//! whether a connectionless request is refused; C reads the clock and the
//! address. Removed by 7.1 Server host, when the connectionless commands
//! move to Rust with the network intake.
use alloc::boxed::Box;
use core::slice;

use server::{Asker, AskerFamily, FloodBook};

/// `netadrtype_t` values the book tells apart (`qcommon.h`).
const NA_BAD: i32 = 0;
const NA_IP: i32 = 4;
const NA_IP6: i32 = 5;

/// Creates the book, no bucket held. C holds it for the process.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_flood_book_new() -> *mut FloodBook {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_FLOOD_BOOK_NEW);
    Box::into_raw(Box::new(FloodBook::new()))
}

/// A connectionless request from an address of `kind` (`netadrtype_t`)
/// with bytes `ip` (4) and `ip6` (16), its bucket looked up at `found_at`
/// and charged at `now`. Returns 1 when refused.
///
/// # Safety
/// `book` came from `idt3_rs_sv_flood_book_new`; `ip` points at 4 bytes and
/// `ip6` at 16.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_flood_address(
    book: *mut FloodBook,
    kind: i32,
    ip: *const u8,
    ip6: *const u8,
    found_at: i32,
    now: i32,
    burst: i32,
    period: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_FLOOD_ADDRESS);
    let (book, ip, ip6) = unsafe {
        (
            &mut *book,
            slice::from_raw_parts(ip, 4),
            slice::from_raw_parts(ip6, 16),
        )
    };
    let family = match kind {
        NA_BAD => AskerFamily::Unknown,
        NA_IP => AskerFamily::V4,
        NA_IP6 => AskerFamily::V6,
        _ => AskerFamily::Unnamed,
    };
    let mut asker = Asker {
        family,
        ..Asker::default()
    };
    asker.v4.copy_from_slice(ip);
    asker.v6.copy_from_slice(ip6);
    i32::from(book.refuses(&asker, found_at, now, burst, period))
}
