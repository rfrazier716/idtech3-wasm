//! Picture files, called by `engine/code/renderercommon/tr_image_rust.c`.
//! Types mirror `tr_image_rust.h`.
use core::mem::offset_of;
use core::slice;

use alloc::boxed::Box;

use formats::image::jpeg::{self, Jpeg};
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
pub unsafe extern "C" fn idt3_rs_image_open(
    format: u32,
    file: *const u8,
    length: usize,
    found: *mut Found,
) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_IMAGE_OPEN);
    let (refusal, result) = match unsafe { open(format, file, length) } {
        Ok(Picture {
            width,
            height,
            top_down,
            ..
        }) => (
            0,
            Found {
                width,
                height,
                detail: 0,
                top_down,
            },
        ),
        Err(refusal) => {
            let (refusal, detail) = code(refusal);
            (
                refusal,
                Found {
                    width: 0,
                    height: 0,
                    detail,
                    top_down: false,
                },
            )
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
pub unsafe extern "C" fn idt3_rs_image_decode(
    format: u32,
    file: *const u8,
    length: usize,
    rgba: *mut u8,
) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_IMAGE_DECODE);
    let decoded = unsafe { open(format, file, length) }.and_then(|picture| {
        picture.decode(unsafe { slice::from_raw_parts_mut(rgba, picture.size()) })
    });
    decoded.err().map_or(0, |refusal| code(refusal).0)
}

/// What a JPEG step leaves for C to print and use. Mirrors
/// `idt3_jpeg_report_t` in `tr_image_rust.h`.
#[repr(C)]
pub struct JpegReport {
    width: u32,
    height: u32,
    /// libjpeg's first warning and its error, without the "Error: " C adds;
    /// empty if there was none.
    warning: [u8; 200],
    error: [u8; 200],
}

// Asserted in tr_image_rust.h as well.
const _: () = assert!(size_of::<JpegReport>() == 408 && offset_of!(JpegReport, error) == 208);

/// Writes `message` as a C string, cut to fit as libjpeg's buffer would not.
fn put(text: &mut [u8; 200], message: Option<jpeg::Message>) {
    struct Into<'a>(&'a mut [u8], usize);
    impl core::fmt::Write for Into<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &byte in s.as_bytes() {
                if self.1 + 1 < self.0.len() {
                    self.0[self.1] = byte;
                    self.1 += 1;
                }
            }
            Ok(())
        }
    }
    let mut into = Into(text, 0);
    if let Some(message) = message {
        let _ = core::fmt::write(&mut into, format_args!("{message}"));
    }
    let end = into.1;
    text[end] = 0;
}

/// Reads the headers, and all the data of a file with more than one scan.
/// Null if there is no picture; `report` says why.
///
/// # Safety
/// `file` has `length` bytes for as long as the result is used, and `report`
/// can be written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_jpeg_start(
    file: *const u8,
    length: usize,
    report: *mut JpegReport,
) -> *mut Jpeg {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_JPEG_START);
    let started = jpeg::start(unsafe { slice::from_raw_parts(file, length) });
    let report = unsafe { &mut *report };
    put(&mut report.warning, started.warning);
    match started.picture {
        Ok(jpeg) => {
            (report.width, report.height) = (jpeg.width(), jpeg.height());
            put(&mut report.error, None);
            Box::into_raw(Box::new(jpeg))
        }
        Err(error) => {
            (report.width, report.height) = (0, 0);
            put(&mut report.error, Some(error));
            core::ptr::null_mut()
        }
    }
}

/// Writes the pixels as RGBA and reads to the end of the file. The pixels
/// are there even if `report` has an error. Frees `jpeg`.
///
/// # Safety
/// `jpeg` is from `idt3_rs_jpeg_start` with the same file, and not used again.
/// `rgba` has four bytes for each pixel, and nothing else refers to them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_jpeg_finish(
    jpeg: *mut Jpeg,
    file: *const u8,
    length: usize,
    rgba: *mut u8,
    report: *mut JpegReport,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_JPEG_FINISH);
    let jpeg = unsafe { Box::from_raw(jpeg) };
    let size = jpeg.width() as usize * jpeg.height() as usize * 4;
    let finished = jpeg.finish(unsafe { slice::from_raw_parts(file, length) }, unsafe {
        slice::from_raw_parts_mut(rgba, size)
    });
    let report = unsafe { &mut *report };
    put(&mut report.warning, finished.warning);
    put(&mut report.error, finished.error);
}

/// Frees a picture C does not want after all.
///
/// # Safety
/// `jpeg` is from `idt3_rs_jpeg_start` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_jpeg_free(jpeg: *mut Jpeg) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_JPEG_FREE);
    drop(unsafe { Box::from_raw(jpeg) });
}
