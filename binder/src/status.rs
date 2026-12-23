//! The status table, called by `engine/code/server/sv_ccmds.c`
//! (`SV_Status_f`). C finds the occupied seats and their values; Rust lays
//! out the text, which C prints.
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};

/// # Safety
/// `s` is null or a C string living for `'a`.
unsafe fn text<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        unsafe { CStr::from_ptr(s) }.to_bytes()
    }
}

/// Copies `bytes` into `out`, cut to fit `cap` and ended with a zero.
///
/// # Safety
/// `out` is null or writable for `cap` bytes.
unsafe fn give(bytes: &[u8], out: *mut c_char, cap: i32) {
    let cap = usize::try_from(cap).unwrap_or(0);
    if out.is_null() || cap == 0 {
        return;
    }
    let n = bytes.len().min(cap - 1);
    let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), n + 1) };
    out[..n].copy_from_slice(&bytes[..n]);
    out[n] = 0;
}

/// The map line and column heads of the table.
///
/// # Safety
/// `map` is a C string; `out` is writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_status_head(map: *const c_char, out: *mut c_char, cap: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_STATUS_HEAD);
    let mut line = Vec::new();
    server::status_head(unsafe { text(map) }, &mut line);
    unsafe { give(&line, out, cap) };
}

/// The line of one occupied seat. `state` is the seat's `clientState_t`
/// (1 zombie, 2 connected, 3 primed, 4 active).
///
/// # Safety
/// `name` and `address` are C strings; `out` is writable for `cap` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_status_line(
    seat: i32,
    score: i32,
    state: i32,
    ping: i32,
    name: *const c_char,
    address: *const c_char,
    rate: i32,
    out: *mut c_char,
    cap: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_STATUS_LINE);
    let presence = match state {
        2 => server::Presence::Connecting,
        1 => server::Presence::Leaving,
        _ => server::Presence::Playing { ping },
    };
    let sitting = server::Sitting {
        seat,
        score,
        presence,
        name: unsafe { text(name) },
        address: unsafe { text(address) },
        rate,
    };
    let mut line = Vec::new();
    server::status_line(&sitting, &mut line);
    unsafe { give(&line, out, cap) };
}
