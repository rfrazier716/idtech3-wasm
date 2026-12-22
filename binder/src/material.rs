//! Material scripts, called by `engine/code/renderergl2/tr_shader_rust.c`.
//!
//! C reads the files, adds them one by one, and then looks up definitions,
//! which it parses itself, in place. Types and codes mirror `tr_shader_rust.h`.
use alloc::boxed::Box;
use core::mem::{offset_of, take};
use core::ptr;

use render::{MaterialLibrary, ScriptFault, ScriptSet};

/// `idt3_materials_t`
#[derive(Default)]
pub struct Materials {
    added: ScriptSet,
    library: MaterialLibrary,
}

/// `idt3_script_fault_t`
#[repr(C)]
pub struct Fault {
    name: *const u8,
    name_length: u32,
    line: u32,
    found: *const u8,
    found_length: u32,
    found_line: u32,
}

// Asserted in tr_shader_rust.h as well.
const _: () = assert!(size_of::<Fault>() == 24 && offset_of!(Fault, found_line) == 20);

// `IDT3_SCRIPT_*` in tr_shader_rust.h
const OK: i32 = 0;
const NOT_OPENED: i32 = 1;
const NOT_CLOSED: i32 = 2;

impl Fault {
    /// The code for C, and the details.
    fn new(fault: ScriptFault) -> (i32, Self) {
        let (code, name, line, found) = match fault {
            ScriptFault::NotOpened { name, line, found } => (NOT_OPENED, name, line, found),
            ScriptFault::NotClosed { name, line } => (NOT_CLOSED, name, line, None),
        };
        let details = Self {
            name: name.as_ptr(),
            name_length: name.len() as u32,
            line: line as u32,
            found: found.map_or(ptr::null(), |(text, _)| text.as_ptr()),
            found_length: found.map_or(0, |(text, _)| text.len() as u32),
            found_line: found.map_or(0, |(_, line)| line as u32),
        };
        (code, details)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_materials_new() -> *mut Materials {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MATERIALS_NEW);
    Box::into_raw(Box::default())
}

/// # Safety
/// `materials` is from `idt3_rs_materials_new` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_materials_free(materials: *mut Materials) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MATERIALS_FREE);
    drop(unsafe { Box::from_raw(materials) });
}

/// # Safety
/// `materials` is live, `script` has `length` bytes, `fault` can be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_materials_add(
    materials: *mut Materials,
    script: *const u8,
    length: usize,
    fault: *mut Fault,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MATERIALS_ADD);
    let (materials, script) =
        unsafe { (&mut *materials, core::slice::from_raw_parts(script, length)) };
    match materials.added.add(script) {
        Ok(()) => OK,
        Err(why) => {
            let (code, details) = Fault::new(why);
            unsafe { fault.write(details) };
            code
        }
    }
}

/// # Safety
/// `materials` is live, and C holds no text from it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_materials_finish(materials: *mut Materials) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MATERIALS_FINISH);
    let materials = unsafe { &mut *materials };
    materials.library = take(&mut materials.added).into_library();
}

/// # Safety
/// `materials` is live, and `name` has `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_materials_find(
    materials: *const Materials,
    name: *const u8,
    length: usize,
) -> *const u8 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MATERIALS_FIND);
    let (materials, name) = unsafe { (&*materials, core::slice::from_raw_parts(name, length)) };
    materials
        .library
        .find(name)
        .map_or(ptr::null(), <[u8]>::as_ptr)
}
