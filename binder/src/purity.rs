//! Pure clients, called by `engine/code/server/sv_client.c`
//! (`SV_VerifyPaks_f`). C finds the pk3s holding the cgame and ui, lists the
//! loaded pk3 checksums and acts on the verdict (drop the client); Rust
//! judges the `cp` report.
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

/// Judges a `cp` report: `words` are its arguments after the command name.
/// `in_paks` is 0 when the cgame or ui is not in a pk3. Returns 0 when the
/// report is stale, 1 when the client is authentic, 2 when it is unpure.
///
/// # Safety
/// `words` is valid for `count` C strings (or null with `count` 0);
/// `loaded` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_purity(
    words: *const *const c_char,
    count: i32,
    in_paks: i32,
    cgame: i32,
    ui: i32,
    loaded: *const c_char,
    feed: i32,
    feed_server_id: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PURITY);
    let count = usize::try_from(count).unwrap_or(0);
    let words: Vec<&[u8]> = if words.is_null() || count == 0 {
        Vec::new()
    } else {
        unsafe { core::slice::from_raw_parts(words, count) }
            .iter()
            .map(|&w| unsafe { text(w) })
            .collect()
    };
    let expected = server::Expectation {
        game: (in_paks != 0).then_some((cgame, ui)),
        loaded: unsafe { text(loaded) },
        feed,
        feed_server_id,
    };
    match server::judge_purity(&words, &expected) {
        server::Purity::Stale => 0,
        server::Purity::Authentic => 1,
        server::Purity::Unpure => 2,
    }
}
