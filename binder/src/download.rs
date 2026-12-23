//! Download requests, called by `engine/code/server/sv_client.c`
//! (`SV_WriteDownloadToClient`). C opens, reads and sends the file; Rust
//! says whether the request may be served and words the refusals.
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

fn code(denial: server::Denial) -> i32 {
    match denial {
        server::Denial::Unreferenced => 1,
        server::Denial::IdPak => 2,
        server::Denial::MissionPak => 3,
        server::Denial::Disabled => 4,
        server::Denial::Missing => 5,
    }
}

fn denial(code: i32) -> server::Denial {
    match code {
        1 => server::Denial::Unreferenced,
        2 => server::Denial::IdPak,
        3 => server::Denial::MissionPak,
        4 => server::Denial::Disabled,
        _ => server::Denial::Missing,
    }
}

/// Returns 0 when the file may be opened, else the refusal: 1 not referenced,
/// 2 id pak, 3 Team Arena pak, 4 autodownload off. `mission_dir` is null when
/// the build has no Team Arena paks.
///
/// # Safety
/// Every pointer is a C string; `mission_dir` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_download_judge(
    name: *const c_char,
    referenced: *const c_char,
    allow: i32,
    game_dir: *const c_char,
    game_paks: i32,
    mission_dir: *const c_char,
    mission_paks: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_DOWNLOAD_JUDGE);
    let paks = |dir, count: i32| server::Paks {
        dir: unsafe { text(dir) },
        count: usize::try_from(count).unwrap_or(0),
    };
    let policy = server::DownloadPolicy {
        referenced: unsafe { text(referenced) },
        allow,
        pure: false,
        game: paks(game_dir, game_paks),
        mission: (!mission_dir.is_null()).then(|| paks(mission_dir, mission_paks)),
    };
    match server::judge_download(unsafe { text(name) }, &policy) {
        Ok(()) => 0,
        Err(d) => code(d),
    }
}

/// Words a refusal (`code` of [`idt3_rs_sv_download_judge`], or 5 when the
/// file could not be opened): the console line after "clientDownload: <seat> : "
/// and the message sent to the client, each cut to fit its buffer and ended
/// with a zero.
///
/// # Safety
/// `name` is a C string; `console` and `message` are writable for their capacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_download_words(
    code: i32,
    name: *const c_char,
    pure: i32,
    console: *mut c_char,
    console_cap: i32,
    message: *mut c_char,
    message_cap: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_DOWNLOAD_WORDS);
    let (line, text_) = server::download_words(denial(code), unsafe { text(name) }, pure != 0);
    for (bytes, out, cap) in [(line, console, console_cap), (text_, message, message_cap)] {
        let cap = usize::try_from(cap).unwrap_or(0);
        if out.is_null() || cap == 0 {
            continue;
        }
        let n = bytes.len().min(cap - 1);
        let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), n + 1) };
        out[..n].copy_from_slice(&bytes[..n]);
        out[n] = 0;
    }
}
