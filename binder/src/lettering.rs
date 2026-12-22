//! Lettering, called by `engine/code/renderergl2/tr_shade_calc.c`
//! (DeformText) for surfaces whose material says `deformVertexes textN`.
use render::{Lettering, Vec3};

/// One character as tr_shade_calc.c stamps it into the batch: centre, half
/// extents, and its cell of the character sheet (s1, t1, s2, t2).
#[repr(C)]
pub struct GlyphOut {
    centre: Vec3,
    left: Vec3,
    up: Vec3,
    st: [f32; 4],
}

/// Writes to `out` the characters (spaces left out) that the sign whose first
/// four batch positions are `xyz` and which faces `normal` becomes for the
/// `length` bytes of `text`, at most `max` of them. Returns the number written.
///
/// # Safety
/// `xyz` has 16 readable floats (four positions of four), `normal` 3, `text`
/// `length` bytes; `out` has `max` writable entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_lettering(
    xyz: *const f32,
    normal: *const f32,
    text: *const u8,
    length: i32,
    out: *mut GlyphOut,
    max: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LETTERING);
    let positions = unsafe { &*xyz.cast::<[[f32; 4]; 4]>() };
    let corners = positions.map(|p| [p[0], p[1], p[2]]);
    let normal = unsafe { *normal.cast::<Vec3>() };
    let length = length.max(0) as usize;
    let text = if length == 0 {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(text, length) }
    };
    let out = unsafe { core::slice::from_raw_parts_mut(out, max.max(0) as usize) };
    let row = Lettering::new(&corners, normal, length);
    let mut written = 0;
    for (slot, glyph) in out.iter_mut().zip(row.glyphs(text)) {
        let [[s1, t1], [s2, t2]] = glyph.cell;
        *slot = GlyphOut {
            centre: glyph.centre,
            left: glyph.left,
            up: glyph.up,
            st: [s1, t1, s2, t2],
        };
        written += 1;
    }
    written
}
