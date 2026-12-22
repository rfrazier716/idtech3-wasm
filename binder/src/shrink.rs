//! Picture sizes before upload, called by `tr_image.c` (`ResampleTexture`,
//! `R_MipMapsRGB`, `R_MipMapNormalHeight`).
use alloc::boxed::Box;
use core::slice;

use render::{Content, Halver};

unsafe extern "C" {
    // The platform's (musl in the product), as R_MipMapsRGB calls it.
    safe fn powf(x: f32, y: f32) -> f32;
}

type PlatformHalver = Halver<fn(f32, f32) -> f32>;

fn platform_pow(x: f32, y: f32) -> f32 {
    powf(x, y)
}

/// The halver, built once; C keeps it opaque and never frees it.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_halver_new() -> *mut PlatformHalver {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_HALVER_NEW);
    Box::into_raw(Box::new(Halver::new(platform_pow as fn(f32, f32) -> f32)))
}

/// Halves a `width` by `height` RGBA picture in place. `content` 0 is colour,
/// 1 a normal map, 2 a normal map with X and height swapped.
///
/// # Safety
/// `halver` came from `idt3_rs_halver_new`; `rgba` has `4 * width * height`
/// writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_halver_halve(
    halver: *const PlatformHalver,
    rgba: *mut u8,
    width: i32,
    height: i32,
    content: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_HALVER_HALVE);
    let (Ok(width), Ok(height)) = (usize::try_from(width), usize::try_from(height)) else {
        return;
    };
    let content = match content {
        0 => Content::Colour,
        n => Content::Normal {
            alpha_first: n == 2,
        },
    };
    let rgba = unsafe { slice::from_raw_parts_mut(rgba, 4 * width * height) };
    unsafe { (*halver).halve(rgba, width, height, content) };
}

/// Stretches a `from_w` by `from_h` RGBA picture to `to_w` by `to_h`.
///
/// # Safety
/// `from` has `4 * from_w * from_h` bytes, `to` `4 * to_w * to_h` writable
/// bytes, not overlapping; all sides positive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_picture_stretch(
    from: *const u8,
    from_w: i32,
    from_h: i32,
    to: *mut u8,
    to_w: i32,
    to_h: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PICTURE_STRETCH);
    let sides = [from_w, from_h, to_w, to_h].map(|n| usize::try_from(n).unwrap_or(0));
    if sides.contains(&0) {
        return;
    }
    let [from_w, from_h, to_w, to_h] = sides;
    let from = unsafe { slice::from_raw_parts(from, 4 * from_w * from_h) };
    let to = unsafe { slice::from_raw_parts_mut(to, 4 * to_w * to_h) };
    render::stretch(from, from_w, from_h, to, to_w, to_h);
}
