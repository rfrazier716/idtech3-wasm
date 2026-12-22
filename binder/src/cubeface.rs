//! Which way each side of a cube map looks, called by `tr_main.c` (`CubeFaceAxes`).
use render::cube_face;

/// Writes the 9 floats (forward, right, up) of a side and answers 1; for a side
/// that is none of the six it writes nothing and answers 0.
///
/// # Safety
/// `axes` has room for 9 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cube_face(side: i32, axes: *mut f32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CUBE_FACE);
    match cube_face(side) {
        Some(face) => {
            unsafe { *axes.cast::<[[f32; 3]; 3]>() = face };
            1
        }
        None => 0,
    }
}
