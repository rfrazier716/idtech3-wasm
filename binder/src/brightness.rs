//! How bright pictures come out, called by `tr_image.c` (`R_SetColorMappings`,
//! `R_LightScaleTexture`, `R_GammaCorrect`).
use alloc::boxed::Box;
use core::slice;

use render::{Brightness, Gamma};

unsafe extern "C" {
    // The platform's (musl in the product), as R_SetColorMappings calls it.
    safe fn pow(x: f64, y: f64) -> f64;
}

/// A setting for the (already clamped) `r_gamma` and `r_intensity`.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_brightness_new(gamma: f32, intensity: f32) -> *mut Brightness {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BRIGHTNESS_NEW);
    Box::into_raw(Box::new(Brightness::new(gamma, intensity, |x, y| {
        pow(x, y)
    })))
}

/// # Safety
/// `setting` came from `idt3_rs_brightness_new` (or is null) and is not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_brightness_free(setting: *mut Brightness) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BRIGHTNESS_FREE);
    if !setting.is_null() {
        drop(unsafe { Box::from_raw(setting) });
    }
}

/// Writes the 256-byte ramp for a display that does gamma itself.
///
/// # Safety
/// `setting` is live; `ramp` has room for 256 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_brightness_ramp(setting: *const Brightness, ramp: *mut u8) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BRIGHTNESS_RAMP);
    unsafe { *ramp.cast::<[u8; 256]>() = *(*setting).ramp() };
}

/// Gamma on `count` raw screen bytes, in place.
///
/// # Safety
/// `setting` is live; `bytes` has `count` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_brightness_screen(
    setting: *const Brightness,
    bytes: *mut u8,
    count: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BRIGHTNESS_SCREEN);
    let Ok(count) = usize::try_from(count) else {
        return;
    };
    unsafe { (*setting).screen(slice::from_raw_parts_mut(bytes, count)) };
}

/// Brightens `pixels` RGBA pixels before upload, in place.
///
/// # Safety
/// `setting` is live; `rgba` has `4 * pixels` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_brightness_picture(
    setting: *const Brightness,
    rgba: *mut u8,
    pixels: i32,
    mipmapped: i32,
    display_gamma: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BRIGHTNESS_PICTURE);
    let Ok(pixels) = usize::try_from(pixels) else {
        return;
    };
    let gamma = if display_gamma != 0 {
        Gamma::Display
    } else {
        Gamma::Pictures
    };
    let rgba = unsafe { slice::from_raw_parts_mut(rgba, 4 * pixels) };
    unsafe { (*setting).picture(rgba, mipmapped != 0, gamma) };
}
