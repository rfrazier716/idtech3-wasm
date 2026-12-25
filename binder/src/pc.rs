//! The PC script parser (`rust/script`), called by
//! `engine/code/qcommon/pc_rust.c`, which the botlib export table points
//! at under `IDT3_RUST_PC`. Guests keep calling `CG_PC_*` / `UI_PC_*` /
//! `BOTLIB_PC_*`; only the host implementation moves.
//!
//! One shared `SourceSet`, as C shares one handle table and one
//! global-define list across all three guests. Warnings queue here and
//! the shim prints them after each call, so no Rust frame is live when
//! C prints. File bytes come from the VFS through the two rust-to-c
//! crossings; the shim guards the empty-name `FS_ReadFile` fatal.
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::ffi::CString;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_void};
use core::ptr::null;

use script::{FileLoader, SourceSet};

pub struct PcState {
    set: SourceSet,
    output: VecDeque<CString>,
    current: Option<CString>,
}

/// `pc_token_t` (q_shared.h): type, subtype, intvalue, floatvalue, string.
#[repr(C)]
pub struct CPcToken {
    ty: i32,
    subtype: i32,
    int_value: i32,
    float_value: f32,
    string: [u8; 1024],
}
const _: () = assert!(core::mem::size_of::<CPcToken>() == 1040);
const _: () = assert!(core::mem::offset_of!(CPcToken, string) == 16);

unsafe extern "C" {
    fn idt3_c_pc_read_file(path: *const c_char, out_buf: *mut *mut c_void) -> i32;
    fn idt3_c_pc_free_file(buf: *mut c_void);
}

struct VfsLoader;
impl FileLoader for VfsLoader {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        let path = CString::new(filename).ok()?;
        let mut buf: *mut c_void = core::ptr::null_mut();
        // SAFETY: shim returns -1 without raising on empty/missing names;
        // a non-negative length means buf holds that many readable bytes
        // until idt3_c_pc_free_file.
        let len = unsafe { idt3_c_pc_read_file(path.as_ptr(), &mut buf) };
        if len < 0 || buf.is_null() {
            return None;
        }
        let bytes = unsafe { core::slice::from_raw_parts(buf.cast::<u8>(), len as usize) }.to_vec();
        unsafe { idt3_c_pc_free_file(buf) };
        Some(bytes)
    }
}

impl PcState {
    fn queue_warnings(&mut self, handle: i32) {
        for w in self.set.take_warnings(handle) {
            if let Ok(c) = CString::new(w) {
                self.output.push_back(c);
            }
        }
    }
}

/// # Safety
/// Returned pointer is owned by Rust; C keeps it opaque for the program.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_new() -> *mut PcState {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_NEW);
    Box::into_raw(Box::new(PcState {
        set: SourceSet::new(),
        output: VecDeque::new(),
        current: None,
    }))
}

/// # Safety
/// `state` from `idt3_rs_pc_new`; `define` NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_add_global_define(
    state: *mut PcState,
    define: *const c_char,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_ADD_GLOBAL_DEFINE);
    let state = unsafe { &mut *state };
    let define = unsafe { CStr::from_ptr(define) }.to_string_lossy();
    i32::from(state.set.add_global_define(&define).is_ok())
}

/// # Safety
/// `state` from `idt3_rs_pc_new`; `filename` NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_load_source(
    state: *mut PcState,
    filename: *const c_char,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_LOAD_SOURCE);
    let state = unsafe { &mut *state };
    let filename = unsafe { CStr::from_ptr(filename) }.to_string_lossy();
    state
        .set
        .load(&mut VfsLoader, &filename)
        .unwrap_or(0)
}

/// # Safety
/// `state` from `idt3_rs_pc_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_free_source(state: *mut PcState, handle: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_FREE_SOURCE);
    let state = unsafe { &mut *state };
    state.queue_warnings(handle);
    i32::from(state.set.free(handle).is_ok())
}

/// # Safety
/// `state` from `idt3_rs_pc_new`; `token` writable `pc_token_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_read_token(
    state: *mut PcState,
    handle: i32,
    token: *mut CPcToken,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_READ_TOKEN);
    let state = unsafe { &mut *state };
    let result = state.set.read_token(&mut VfsLoader, handle);
    state.queue_warnings(handle);
    match result {
        Ok(Some(t)) => {
            let out = unsafe { &mut *token };
            out.ty = t.ty as i32;
            out.subtype = t.subtype;
            out.int_value = t.int_value;
            out.float_value = t.float_value;
            // Token text is latin-1 mapped bytes; write bytes back 1:1.
            let bytes: Vec<u8> = t.text.chars().map(|c| c as u32 as u8).collect();
            let n = bytes.len().min(1023);
            out.string[..n].copy_from_slice(&bytes[..n]);
            out.string[n] = 0;
            1
        }
        _ => 0,
    }
}

/// # Safety
/// `state` from `idt3_rs_pc_new`; `filename` has 1024 writable bytes,
/// `line` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_source_file_and_line(
    state: *mut PcState,
    handle: i32,
    filename: *mut u8,
    line: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_SOURCE_FILE_AND_LINE);
    let _rewrite_guard =
        crate::stats::guard(crate::stats::seam::IDT3_RS_PC_SOURCE_FILE_AND_LINE);
    let state = unsafe { &mut *state };
    match state.set.file_and_line(handle) {
        Ok((name, l)) => {
            let bytes = name.as_bytes();
            let n = bytes.len().min(1023);
            unsafe {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), filename, n);
                *filename.add(n) = 0;
                *line = l;
            }
            1
        }
        Err(_) => 0,
    }
}

/// # Safety
/// `state` from `idt3_rs_pc_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_remove_all_global_defines(state: *mut PcState) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_REMOVE_ALL_GLOBAL_DEFINES);
    let _rewrite_guard =
        crate::stats::guard(crate::stats::seam::IDT3_RS_PC_REMOVE_ALL_GLOBAL_DEFINES);
    let state = unsafe { &mut *state };
    state.set.remove_all_global_defines();
}

/// # Safety
/// `state` from `idt3_rs_pc_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_check_open_handles(state: *mut PcState) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_CHECK_OPEN_HANDLES);
    let state = unsafe { &mut *state };
    for handle in state.set.open_handles() {
        if let Ok((name, _)) = state.set.file_and_line(handle) {
            if let Ok(c) = CString::new(alloc::format!("file {} still open in precompiler\n", name))
            {
                state.output.push_back(c);
            }
        }
    }
}

/// Next queued warning line, or null. Valid until the next call.
///
/// # Safety
/// `state` from `idt3_rs_pc_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_pc_output(state: *mut PcState) -> *const c_char {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PC_OUTPUT);
    let state = unsafe { &mut *state };
    state.current = state.output.pop_front();
    match &state.current {
        Some(c) => c.as_ptr(),
        None => null(),
    }
}
