//! Size and tags of models, called by
//! `engine/code/renderergl2/tr_model_rust.c`. Types mirror `tr_model_rust.h`.
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::mem::offset_of;
use core::slice;

use formats::model::{Model, Placement};
use render::{Rig, Vec3};

/// Of all models since the renderer started, in the order they came.
pub struct Rigs(Vec<Rig>);

// `orientation_t` is a `Placement`. Asserted in tr_model_rust.h as well.
const _: () = assert!(size_of::<Placement>() == 48 && offset_of!(Placement, axes) == 12);

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_rigs_new() -> *mut Rigs {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_RIGS_NEW);
    Box::into_raw(Box::new(Rigs(Vec::new())))
}

/// # Safety
/// `rigs` is from `idt3_rs_rigs_new` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_rigs_free(rigs: *mut Rigs) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_RIGS_FREE);
    drop(unsafe { Box::from_raw(rigs) });
}

/// The number of the new rig, from 1. 0 if the file is damaged.
///
/// # Safety
/// `rigs` is live and `file` has `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_rigs_add(rigs: *mut Rigs, file: *const u8, length: usize) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_RIGS_ADD);
    let (Rigs(rigs), file) = unsafe { (&mut *rigs, slice::from_raw_parts(file, length)) };
    let Ok(model) = Model::open(file) else {
        return 0;
    };
    rigs.push(Rig::new(&model));
    rigs.len() as u32
}

impl Rigs {
    fn get(&self, number: u32) -> Option<&Rig> {
        self.0.get((number as usize).checked_sub(1)?)
    }
}

/// False, and nothing written, if there is no such rig.
///
/// # Safety
/// `rigs` is live, `mins` and `maxs` can be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_rig_bounds(
    rigs: *const Rigs,
    number: u32,
    mins: *mut Vec3,
    maxs: *mut Vec3,
) -> bool {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_RIG_BOUNDS);
    let Some([low, high]) = unsafe { &*rigs }.get(number).map(Rig::bounds) else {
        return false;
    };
    unsafe {
        mins.write(low);
        maxs.write(high);
    }
    true
}

/// False, and nothing written, if there is no such rig or tag.
///
/// # Safety
/// `rigs` is live, `tag` is a string, and `place` can be written. The two may
/// overlap, because guests choose them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_rig_place(
    rigs: *const Rigs,
    number: u32,
    tag: *const c_char,
    from: i32,
    to: i32,
    part: f32,
    place: *mut Placement,
) -> bool {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_RIG_PLACE);
    let found = unsafe { &*rigs }.get(number).and_then(|rig| {
        let tag = unsafe { CStr::from_ptr(tag) };
        rig.place(tag.to_bytes(), [from, to], part)
    });
    let Some(found) = found else { return false };
    unsafe { place.write(found) };
    true
}
