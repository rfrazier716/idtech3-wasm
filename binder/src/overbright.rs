//! Lightmap and light-grid colour, called by `tr_bsp.c` (`R_ColorShiftLightingBytes`,
//! `R_ColorShiftLightingFloats`).
use render::Overbright;

/// Shows one stored RGBA colour at the screen's brightness. `input` and `output`
/// may be the same four bytes.
///
/// # Safety
/// `input` has 4 readable bytes, `output` 4 writable ones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_overbright_bytes(input: *const u8, output: *mut u8, shift: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_OVERBRIGHT_BYTES);
    let color = unsafe { input.cast::<[u8; 4]>().read() };
    unsafe {
        output
            .cast::<[u8; 4]>()
            .write(Overbright::new(shift).bytes(color))
    };
}

/// The same for four floats (0 to 255 in, 0 to 1 out). `input` and `output`
/// may be the same four floats.
///
/// # Safety
/// `input` has 4 readable floats, `output` 4 writable ones (any alignment of a float).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_overbright_floats(
    input: *const f32,
    output: *mut f32,
    shift: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_OVERBRIGHT_FLOATS);
    let color = unsafe { input.cast::<[f32; 4]>().read() };
    unsafe {
        output
            .cast::<[f32; 4]>()
            .write(Overbright::new(shift).floats(color))
    };
}
