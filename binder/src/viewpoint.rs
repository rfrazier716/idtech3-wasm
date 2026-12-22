//! The camera's modelview matrix, called by `tr_main.c` (`R_RotateForViewer`).
use render::Camera;

/// Writes the 16 floats taking world space to the eye's.
///
/// # Safety
/// `origin` has 3 readable floats, `axes` 9; `matrix` has room for 16.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_view_matrix(
    origin: *const f32,
    axes: *const f32,
    matrix: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VIEW_MATRIX);
    let camera = Camera {
        origin: unsafe { *origin.cast::<[f32; 3]>() },
        axes: unsafe { *axes.cast::<[[f32; 3]; 3]>() },
    };
    unsafe { *matrix.cast::<[f32; 16]>() = camera.world_to_eye() };
}
