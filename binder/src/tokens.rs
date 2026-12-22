//! The text tokenizer, called by `COM_ParseExt` in
//! `engine/code/qcommon/q_shared.c`.
use formats::tokens::{Lines, MAX_TOKEN, Text, next};

/// NUL-terminated C text.
struct CText(*const u8);

impl Text for CText {
    fn byte(&self, at: usize) -> u8 {
        // SAFETY: `next` asks only for positions up to the terminating NUL,
        // plus the one behind a `/` that is not the NUL (idt3_rs_parse_token).
        unsafe { *self.0.add(at) }
    }
}

/// Reads one token from `data` into `token` and returns the text behind it,
/// null at the end of the text or when `data` is null.
///
/// # Safety
/// `data` is null or NUL-terminated text, readable up to and including the
/// NUL (a quoted string cut off by the NUL is returned one byte past it, as
/// the caller must not read from there); `token` has 1024 writable bytes;
/// `lines` and `token_line` are writable ints.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_parse_token(
    data: *const u8,
    breaks: i32,
    token: *mut u8,
    lines: *mut i32,
    token_line: *mut i32,
) -> *const u8 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PARSE_TOKEN);
    let (out, lines, token_line) = unsafe {
        (
            &mut *token.cast::<[u8; MAX_TOKEN]>(),
            &mut *lines,
            &mut *token_line,
        )
    };
    let mut at = Lines {
        read: *lines,
        token: 0,
    };
    let next = if data.is_null() {
        out[0] = 0;
        None
    } else {
        next(&CText(data), 0, breaks != 0, &mut at, out)
    };
    *lines = at.read;
    *token_line = at.token;
    next.map_or(core::ptr::null(), |n| unsafe { data.add(n) })
}
