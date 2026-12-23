//! Reliable server commands, called by `engine/code/server/sv_main.c`
//! (`SV_AddServerCommand`), `sv_snapshot.c` (writing them to the client),
//! `sv_client.c` (the move key, a new connection), `sv_net_chan.c` (the
//! legacy netchan key), `sv_bot.c` (the bot console) and `sv_init.c` (a new
//! client array). Rust keeps the texts and decides what is kept; C keeps the
//! sequence numbers, the drop and the prints.
use alloc::boxed::Box;
use core::ffi::{CStr, c_char};

use server::{Outbox, Posted, Stream};

/// Creates the outbox, nothing kept. C holds it for the process.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_outbox_new() -> *mut Outbox {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_OUTBOX_NEW);
    Box::into_raw(Box::new(Outbox::new()))
}

/// Slot `slot` reads empty everywhere; every slot if `slot` is negative.
///
/// # Safety
/// `outbox` came from `idt3_rs_sv_outbox_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_outbox_clear(outbox: *mut Outbox, slot: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_OUTBOX_CLEAR);
    let outbox = unsafe { &mut *outbox };
    match usize::try_from(slot) {
        Ok(slot) => outbox.clear(slot),
        Err(_) => outbox.clear_all(),
    }
}

/// Gives the C string `text` to the client in `slot`. `sequence` is its
/// last given sequence number, moved on unless the result is 0. Returns 0
/// not primed (nothing changed), 1 kept, 2 not kept and the client must be
/// dropped, 3 not kept (the client is already going).
///
/// # Safety
/// `outbox` came from `idt3_rs_sv_outbox_new`; `text` is a C string;
/// `sequence` is valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_outbox_post(
    outbox: *mut Outbox,
    slot: i32,
    primed: i32,
    sequence: *mut i32,
    acknowledged: i32,
    gamestate_lost: i32,
    text: *const c_char,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_OUTBOX_POST);
    let Ok(slot) = usize::try_from(slot) else {
        return 0;
    };
    let text = unsafe { CStr::from_ptr(text) }.to_bytes();
    let stream = Stream {
        primed: primed != 0,
        sequence: unsafe { *sequence },
        acknowledged,
        gamestate_lost: gamestate_lost != 0,
    };
    let (code, moved) = match unsafe { (*outbox).post(slot, stream, text) } {
        Posted::Unprimed => return 0,
        Posted::Kept(n) => (1, n),
        Posted::Overflow(n) => (2, n),
        Posted::Lost(n) => (3, n),
    };
    unsafe { *sequence = moved };
    code
}

/// Copies what the client in `slot` reads under `sequence` into `buf`
/// (`size` bytes, at least 1), cut short, terminated and the rest zeroed
/// like `Q_strncpyz` (`buf` may be guest memory); returns its full length.
///
/// # Safety
/// `outbox` came from `idt3_rs_sv_outbox_new`; `buf` is writable for
/// `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_outbox_read(
    outbox: *const Outbox,
    slot: i32,
    sequence: i32,
    buf: *mut u8,
    size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_OUTBOX_READ);
    let size = usize::try_from(size).unwrap_or(1).max(1);
    let buf = unsafe { core::slice::from_raw_parts_mut(buf, size) };
    let text =
        usize::try_from(slot).map_or(&[][..], |slot| unsafe { (*outbox).read(slot, sequence) });
    let n = text.len().min(size - 1);
    buf[..n].copy_from_slice(&text[..n]);
    buf[n..].fill(0);
    text.len() as i32
}
