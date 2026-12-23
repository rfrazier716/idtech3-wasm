//! The remote console, called by `engine/code/server/sv_main.c`
//! (`SVC_RemoteCommand`). Rust decides whether an rcon packet is obeyed and
//! which command it runs, and keeps the bucket bad attempts are charged to;
//! C asks the per-address flood limit, prints, redirects and runs the
//! command. Removed by 7.1 Server host, when the connectionless commands
//! move to Rust with the network intake.
use alloc::boxed::Box;
use core::ffi::{CStr, c_char};
use core::slice;

use server::{Rcon, RemoteConsole};

/// Verdicts returned to C.
const DROPPED: i32 = 0;
const UNSET: i32 = 1;
const REFUSED: i32 = 2;
const OBEY: i32 = 3;

/// Creates the console, no bad attempt charged. C holds it for the process.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_rcon_new() -> *mut RemoteConsole {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_RCON_NEW);
    Box::into_raw(Box::new(RemoteConsole::new()))
}

/// An rcon packet: its raw line, its second word and the server's password,
/// at `now`. Returns 0 dropped, 1 no password set, 2 bad password, 3 obey;
/// for 3 the command is written to `command` (NUL-terminated, cut to
/// `size - 1` bytes), otherwise `command` is left alone.
///
/// # Safety
/// `console` came from `idt3_rs_sv_rcon_new`; `line`, `offered` and
/// `password` are NUL-terminated; `command` points at `size` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_rcon(
    console: *mut RemoteConsole,
    line: *const c_char,
    offered: *const c_char,
    password: *const c_char,
    now: i32,
    command: *mut u8,
    size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_RCON);
    let (console, line, offered, password) = unsafe {
        (
            &mut *console,
            CStr::from_ptr(line).to_bytes(),
            CStr::from_ptr(offered).to_bytes(),
            CStr::from_ptr(password).to_bytes(),
        )
    };
    match console.judge(line, offered, password, now) {
        Rcon::Dropped => DROPPED,
        Rcon::Unset => UNSET,
        Rcon::Refused => REFUSED,
        Rcon::Obey(text) => {
            let size = usize::try_from(size).unwrap_or(0);
            if size > 0 {
                let out = unsafe { slice::from_raw_parts_mut(command, size) };
                let n = text.len().min(size - 1);
                out[..n].copy_from_slice(&text[..n]);
                out[n] = 0;
            }
            OBEY
        }
    }
}
