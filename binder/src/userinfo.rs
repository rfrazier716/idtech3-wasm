//! Client settings, called by `engine/code/server/sv_client.c`
//! (`SV_UserinfoChanged`). Rust reads the userinfo and writes its
//! corrections back; C keeps the client, formats its address and drops it
//! when told to.
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};

/// `idt3_sv_userline_t`: what C knows of the connection.
#[repr(C)]
pub struct CLine {
    unthrottled: i32,
    legacy: i32,
    fps: i32,
    interval: i32,
}

/// `idt3_sv_settings_t`: what the userinfo means.
#[repr(C)]
pub struct CSettings {
    rate: i32,
    interval: i32,
    repace: i32,
    voice: i32,
    overlong: i32,
    lost: i32,
}

/// Copies `text` into `buf` (`size` bytes, at least 1), cut short and
/// terminated, the rest zeroed like `Q_strncpyz`.
fn fill(buf: &mut [u8], text: &[u8]) {
    let n = text.len().min(buf.len() - 1);
    buf[..n].copy_from_slice(&text[..n]);
    buf[n..].fill(0);
}

/// Reads the client's `userinfo` (`userinfo_size` bytes, a C string
/// shorter than that), rewriting it in place; the name goes to `name`
/// (`name_size` bytes), the rest to `out`.
///
/// # Safety
/// `userinfo` is a writable C string buffer of `userinfo_size` bytes;
/// `address` is a C string; `name` is writable for `name_size` bytes (at
/// least 1); `line` and `out` are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_userinfo(
    userinfo: *mut c_char,
    userinfo_size: i32,
    address: *const c_char,
    line: *const CLine,
    name: *mut u8,
    name_size: i32,
    out: *mut CSettings,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_USERINFO);
    let line = unsafe { &*line };
    let address = unsafe { CStr::from_ptr(address) }.to_bytes();
    let mut text: Vec<u8> = unsafe { CStr::from_ptr(userinfo) }.to_bytes().to_vec();
    let settings = server::read_userinfo(
        &mut text,
        &server::Userline {
            unthrottled: line.unthrottled != 0,
            legacy: line.legacy != 0,
            address,
            fps: line.fps,
            interval: line.interval,
        },
    );
    let size = usize::try_from(userinfo_size).unwrap_or(1).max(1);
    fill(
        unsafe { core::slice::from_raw_parts_mut(userinfo.cast::<u8>(), size) },
        &text,
    );
    let name_size = usize::try_from(name_size).unwrap_or(1).max(1);
    fill(
        unsafe { core::slice::from_raw_parts_mut(name, name_size) },
        &settings.name,
    );
    unsafe {
        *out = CSettings {
            rate: settings.rate,
            interval: settings.interval,
            repace: i32::from(settings.repace),
            voice: i32::from(settings.voice),
            overlong: i32::from(settings.overlong),
            lost: i32::from(settings.lost),
        };
    }
}
