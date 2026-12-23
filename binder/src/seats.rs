//! Seat lookup for the operator's player commands, called by
//! `engine/code/server/sv_ccmds.c` (`SV_GetPlayerByHandle`,
//! `SV_GetPlayerByNum`). C keeps the clients and prints the refusals; Rust
//! decides which seat a handle or number names.
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::slice;
use server::Named;

/// Bytes of a client name field (`MAX_NAME_LENGTH`).
const NAME_FIELD: usize = 32;

/// # Safety
/// `text` is a NUL-terminated string.
unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    unsafe { CStr::from_ptr(text) }.to_bytes()
}

/// The seat a handle (a number or a name) names, or -1.
///
/// # Safety
/// `handle` is a NUL-terminated string; `names` points at `count` name
/// fields of 32 bytes and `used` at `count` flags.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_player_handle(
    handle: *const c_char,
    names: *const u8,
    used: *const u8,
    count: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PLAYER_HANDLE);
    let count = usize::try_from(count).unwrap_or(0);
    let (names, used) = unsafe {
        (
            slice::from_raw_parts(names, count * NAME_FIELD),
            slice::from_raw_parts(used, count),
        )
    };
    let seats: Vec<Option<&[u8]>> = names
        .chunks(NAME_FIELD)
        .zip(used)
        .map(|(field, &used)| {
            let end = field.iter().position(|&b| b == 0).unwrap_or(NAME_FIELD);
            (used != 0).then_some(&field[..end])
        })
        .collect();
    server::by_handle(unsafe { bytes(handle) }, &seats).map_or(-1, |seat| seat as i32)
}

/// The seat a number names: the seat, or -1 not digits, -2 out of range,
/// -3 nobody there.
///
/// # Safety
/// `text` is a NUL-terminated string; `used` points at `count` flags and
/// `idnum` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_player_number(
    text: *const c_char,
    used: *const u8,
    count: i32,
    idnum: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PLAYER_NUMBER);
    let used: Vec<bool> =
        unsafe { slice::from_raw_parts(used, usize::try_from(count).unwrap_or(0)) }
            .iter()
            .map(|&u| u != 0)
            .collect();
    match server::by_number(unsafe { bytes(text) }, &used) {
        Named::NotANumber => -1,
        Named::OutOfRange(n) => {
            unsafe { *idnum = n };
            -2
        }
        Named::Empty(n) => {
            unsafe { *idnum = n };
            -3
        }
        Named::Taken(seat) => seat as i32,
    }
}
