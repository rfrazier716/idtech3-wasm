//! Wildcard matching, called by `engine/code/qcommon/common.c` (`Com_Filter`,
//! `Com_FilterPath`): behind `cvarlist`, `cmdlist` and the listing of
//! directories on the host.
use core::ffi::{CStr, c_char};

/// Whether `pattern` matches the start of `text`, 1 or 0. `path` is non-zero
/// when `text` is a file path (separators alike, only its first 63 bytes
/// count), zero for the name of a cvar or a command.
///
/// # Safety
/// Both are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pattern_matches(
    pattern: *const c_char,
    text: *const c_char,
    path: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PATTERN_MATCHES);
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let text = unsafe { CStr::from_ptr(text) }.to_bytes();
    let found = if path != 0 {
        vfs::path_matches(pattern, text)
    } else {
        vfs::matches_name(pattern, text)
    };
    i32::from(found)
}
