//! Info string listings, called by `engine/code/qcommon/common.c`
//! (`Info_Print`, behind `serverinfo`, `systeminfo`, `dumpuser` and
//! `clientinfo`). Rust reads the string and lays out each line; C prints the
//! two halves of the line, so the console's message limit cuts each as before.
use core::ffi::{CStr, c_char};

/// Copies `parts` one after another into `out`, cut to fit `cap` and ended
/// with a zero.
///
/// # Safety
/// `out` is writable for `cap` bytes, `cap` at least 1.
unsafe fn give(parts: &[&[u8]], pad: usize, out: *mut c_char, cap: usize) {
    let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), cap) };
    let room = cap - 1;
    let mut n = 0;
    for &b in parts
        .iter()
        .flat_map(|p| p.iter())
        .chain(core::iter::repeat_n(&b' ', pad))
    {
        if n == room {
            break;
        }
        out[n] = b;
        n += 1;
    }
    out[n] = 0;
}

/// The next line of the listing of `info`, starting `*at` bytes in. The key,
/// padded to its column, goes to `key`, the value to `value`; `*at` moves past
/// the entry. Returns 0 when the listing is over, 1 for a key and its value,
/// 2 for a last key with no value (the listing ends after it).
///
/// # Safety
/// `info` is a C string at least `*at` bytes long; `key` and `value` are
/// writable for `key_cap` and `value_cap` bytes, each at least 1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_info_line(
    info: *const c_char,
    at: *mut i32,
    key: *mut c_char,
    key_cap: i32,
    value: *mut c_char,
    value_cap: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_INFO_LINE);
    let info = unsafe { CStr::from_ptr(info) }.to_bytes();
    let from = usize::try_from(unsafe { *at }).unwrap_or(0).min(info.len());
    let Some(line) = netcode::info::listing(&info[from..]).next() else {
        return 0;
    };
    let (key_cap, value_cap) = (key_cap.max(1) as usize, value_cap.max(1) as usize);
    unsafe {
        give(&[line.key], line.pad, key, key_cap);
        give(&[line.value.unwrap_or(&[])], 0, value, value_cap);
        *at = i32::try_from(from + line.rest).unwrap_or(i32::MAX);
    }
    if line.value.is_some() { 1 } else { 2 }
}
