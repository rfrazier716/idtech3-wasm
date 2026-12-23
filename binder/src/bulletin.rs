//! Configstrings, called by `engine/code/server/sv_init.c`
//! (`SV_SetConfigstring`, `SV_GetConfigstring`, `SV_UpdateConfigstrings`,
//! `SV_ClearServer`), `sv_client.c` (`SV_DirectConnect`, the gamestate) and
//! the loopback harness. Rust keeps the entries and what each client slot
//! is owed; C keeps the clients and sends the commands Rust words.
use alloc::boxed::Box;

use server::{BadEntry, Bulletin, ENTRIES, Reader, SLOTS, Standing};

/// `idt3_sv_reader_t`
#[repr(C)]
pub struct CReader {
    /// 0 not in the game yet, 1 loading the map (`CS_PRIMED`), 2 in the
    /// world (`CS_ACTIVE`).
    standing: i32,
    hides_server_info: i32,
}

fn reader(standing: i32, hides_server_info: i32) -> Reader {
    Reader {
        standing: match standing {
            1 => Standing::Loading,
            2 => Standing::Present,
            _ => Standing::Away,
        },
        hides_server_info: hides_server_info != 0,
    }
}

/// Creates the board, every entry empty. C holds it for the process.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_cs_new() -> *mut Bulletin {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_NEW);
    Box::into_raw(Box::new(Bulletin::new()))
}

/// A new level: every entry empty.
///
/// # Safety
/// `board` came from `idt3_rs_sv_cs_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_cs_wipe(board: *mut Bulletin) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_WIPE);
    unsafe { (*board).wipe() };
}

/// Client slot `slot` was taken by a new connection.
///
/// # Safety
/// `board` came from `idt3_rs_sv_cs_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_cs_seat(board: *mut Bulletin, slot: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_SEAT);
    if let Ok(slot) = usize::try_from(slot) {
        unsafe { (*board).seat(slot) };
    }
}

/// Posts the C string `text` under `entry`. Returns -1 for a bad entry, 0
/// if it already read so, else 1 with `tell` set to the slots to send it to
/// now (bit n: slot n). `readers` holds `count` clients, slot order.
///
/// # Safety
/// `board` came from `idt3_rs_sv_cs_new`; `text` is a C string; `readers`
/// is readable for `count` structs; `tell` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_cs_post(
    board: *mut Bulletin,
    entry: i32,
    text: *const core::ffi::c_char,
    live: i32,
    readers: *const CReader,
    count: i32,
    tell: *mut u64,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_POST);
    let text = unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes();
    let mut seen = [reader(0, 0); SLOTS];
    let count = usize::try_from(count).unwrap_or(0).min(SLOTS);
    for (slot, r) in seen.iter_mut().enumerate().take(count) {
        let c = unsafe { &*readers.add(slot) };
        *r = reader(c.standing, c.hides_server_info);
    }
    let Ok(entry) = usize::try_from(entry) else {
        return -1;
    };
    match unsafe { (*board).post(entry, text, live != 0, &seen[..count]) } {
        Err(BadEntry) => -1,
        Ok(None) => 0,
        Ok(Some(slots)) => {
            unsafe { *tell = slots };
            1
        }
    }
}

/// Copies entry `entry` into `buf` (`size` bytes, at least 1), cut short,
/// terminated and the rest zeroed like `Q_strncpyz`; returns its full
/// length, or -1 for a bad entry (`buf` then all zero).
///
/// # Safety
/// `board` came from `idt3_rs_sv_cs_new`; `buf` is writable for `size`
/// bytes and `size` is at least 1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_cs_read(
    board: *const Bulletin,
    entry: i32,
    buf: *mut u8,
    size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_READ);
    let size = usize::try_from(size).unwrap_or(1).max(1);
    let buf = unsafe { core::slice::from_raw_parts_mut(buf, size) };
    let entry = usize::try_from(entry).unwrap_or(ENTRIES);
    match unsafe { (*board).read_into(entry, buf) } {
        Ok(len) => len as i32,
        Err(BadEntry) => -1,
    }
}

/// The client in `slot` enters the world: writes to `due` (room for every
/// entry) the entries it was owed and may read, ascending; returns how many.
///
/// # Safety
/// `board` came from `idt3_rs_sv_cs_new`; `due` is writable for
/// `MAX_CONFIGSTRINGS` ints.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_cs_settle(
    board: *mut Bulletin,
    slot: i32,
    hides_server_info: i32,
    due: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_SETTLE);
    let Ok(slot) = usize::try_from(slot) else {
        return 0;
    };
    let owed = unsafe { (*board).settle(slot, reader(2, hides_server_info)) };
    let mut n = 0;
    for entry in owed.iter() {
        unsafe { *due.add(n) = entry as i32 };
        n += 1;
    }
    n as i32
}

/// Writes the `part`th command telling entry `entry` into `buf` (`size`
/// bytes), terminated; returns its length, or -1 when there is no such
/// part (or entry, or the line does not fit).
///
/// # Safety
/// `board` came from `idt3_rs_sv_cs_new`; `buf` is writable for `size`
/// bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_cs_notice(
    board: *const Bulletin,
    entry: i32,
    part: i32,
    buf: *mut u8,
    size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CS_NOTICE);
    let (Ok(entry), Ok(part), Ok(size)) = (
        usize::try_from(entry),
        usize::try_from(part),
        usize::try_from(size),
    ) else {
        return -1;
    };
    let Ok(mut notices) = (unsafe { (*board).notices(entry) }) else {
        return -1;
    };
    let Some(notice) = notices.nth(part) else {
        return -1;
    };
    let line = notice.line();
    if line.len() >= size {
        return -1;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(line.as_ptr(), buf, line.len());
        *buf.add(line.len()) = 0;
    }
    line.len() as i32
}
