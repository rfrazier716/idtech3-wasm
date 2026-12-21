//! Picture files, called by `engine/code/renderercommon/tr_image_rust.c`.
//! Types mirror `tr_image_rust.h`.
use core::mem::offset_of;
use core::slice;

use formats::image::{Format, Picture, Refusal};

/// What C has to know before there are pixels.
#[repr(C)]
pub struct Found {
    width: u32,
    height: u32,
    /// The number that belongs to a refusal.
    detail: u32,
    top_down: bool,
}

// Asserted in tr_image_rust.h as well.
const _: () = assert!(size_of::<Found>() == 16 && offset_of!(Found, top_down) == 12);

/// # Safety
/// `file` has `length` bytes for as long as the result is used.
unsafe fn open<'a>(format: u32, file: *const u8, length: usize) -> Result<Picture<'a>, Refusal> {
    let format = match format {
        0 => Format::Png,
        1 => Format::Tga,
        2 => Format::Pcx,
        4 => Format::Pvr,
        _ => Format::Bmp,
    };
    Picture::open(format, unsafe { slice::from_raw_parts(file, length) })
}

/// `idt3_refusal_t`, and the detail.
fn code(refusal: Refusal) -> (u32, u32) {
    match refusal {
        Refusal::NoHeader => (1, 0),
        Refusal::Cut => (2, 0),
        Refusal::Size => (3, 0),
        Refusal::Variant => (4, 0),
        Refusal::ColorMap => (5, 0),
        Refusal::Depth(bits) => (6, bits.into()),
        Refusal::FileSize(bytes) => (7, bytes),
        Refusal::Offset => (8, 0),
        Refusal::Compressed => (9, 0),
        Refusal::NoPalette => (10, 0),
        Refusal::Damaged => (11, 0),
        Refusal::Coding(kind) => (12, kind.into()),
        Refusal::Arrangement(kind) => (13, kind.into()),
    }
}

/// 0, or why there is no picture.
///
/// # Safety
/// `file` has `length` bytes and `found` can be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_image_open(format: u32, file: *const u8, length: usize, found: *mut Found) -> u32 {
    let (refusal, result) = match unsafe { open(format, file, length) } {
        Ok(Picture { width, height, top_down, .. }) => (0, Found { width, height, detail: 0, top_down }),
        Err(refusal) => {
            let (refusal, detail) = code(refusal);
            (refusal, Found { width: 0, height: 0, detail, top_down: false })
        }
    };
    unsafe { found.write(result) };
    refusal
}

/// 0, or why there is no picture after all.
///
/// # Safety
/// `idt3_rs_image_open` accepted the same file. `rgba` has four bytes for each
/// pixel it found, and nothing else refers to them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_image_decode(format: u32, file: *const u8, length: usize, rgba: *mut u8) -> u32 {
    let decoded = unsafe { open(format, file, length) }
        .and_then(|picture| picture.decode(unsafe { slice::from_raw_parts_mut(rgba, picture.size()) }));
    decoded.err().map_or(0, |refusal| code(refusal).0)
}
