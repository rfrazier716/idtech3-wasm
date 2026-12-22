//! The far limit of a view's depth, called by `tr_main.c` (`R_SetFarClip`).
use render::far_clip;

/// Distance from the eye to the farthest corner of the visible box.
///
/// # Safety
/// `bounds` has 6 readable floats (low corner, high corner); `eye` has 3.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_far_clip(bounds: *const f32, eye: *const f32) -> f32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FAR_CLIP);
    let b = unsafe { *bounds.cast::<[[f32; 3]; 2]>() };
    far_clip(b, unsafe { *eye.cast::<[f32; 3]>() }, |x| sqrtf(x))
}

unsafe extern "C" {
    // The platform's (musl in the product). R_SetFarClip roots the single
    // value in double and stores it back in single; that is exactly sqrtf, and
    // LLVM folds it to sqrtf anyway.
    safe fn sqrtf(x: f32) -> f32;
}
