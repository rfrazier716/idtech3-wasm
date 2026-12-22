//! The view's bounding planes, called by `tr_main.c` (`R_SetupFrustum`).
use render::{Opening, bounding_planes};

/// Fills `normals` (5 x 3 floats), `dists` (5) and `signbits` (5) with the four
/// side planes, then the far one if `z_far` is not zero. Returns the number of planes.
///
/// # Safety
/// `origin` has 3 readable floats, `axis` 9; `normals` 15, `dists` 5 and
/// `signbits` 5 are writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn idt3_rs_view_planes(
    normals: *mut f32,
    dists: *mut f32,
    signbits: *mut i32,
    origin: *const f32,
    axis: *const f32,
    x_min: f32,
    x_max: f32,
    y_max: f32,
    z_proj: f32,
    z_far: f32,
    stereo: f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VIEW_PLANES);
    let (origin, axis) = unsafe { (*origin.cast::<[f32; 3]>(), *axis.cast::<[[f32; 3]; 3]>()) };
    let lens = Opening {
        x_min,
        x_max,
        y_max,
        z_proj,
    };
    let (sides, far) = bounding_planes(origin, axis, lens, z_far, stereo);
    let mut count = 0;
    for plane in sides.iter().chain(far.as_ref()) {
        unsafe {
            *normals.cast::<[f32; 3]>().add(count) = plane.normal;
            *dists.add(count) = plane.dist;
            *signbits.add(count) = i32::from(plane.signbits);
        }
        count += 1;
    }
    count as i32
}
