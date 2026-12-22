//! The noise field, called by `engine/code/renderercommon/tr_noise.c`.
use alloc::boxed::Box;

use render::Noise;

/// `draws` are the 512 results of `rand()` that `R_NoiseInit` made, in order.
///
/// # Safety
/// `draws` has 512 readable ints.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_noise_new(draws: *const i32, rand_max: i32) -> *mut Noise {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_NOISE_NEW);
    let draws = unsafe { &*draws.cast::<[i32; 512]>() };
    Box::into_raw(Box::new(Noise::new(draws, rand_max)))
}

/// # Safety
/// `field` came from `idt3_rs_noise_new` and is not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_noise_free(field: *mut Noise) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_NOISE_FREE);
    drop(unsafe { Box::from_raw(field) });
}

/// # Safety
/// `field` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_noise_get(
    field: *const Noise,
    x: f32,
    y: f32,
    z: f32,
    t: f64,
) -> f32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_NOISE_GET);
    unsafe { &*field }.get(x, y, z, t)
}
