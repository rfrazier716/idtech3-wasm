//! The view's projection matrix, called by `tr_projection_rust.c`
//! (`R_SetupProjection`, `R_SetupProjectionZ`).
use render::{PortalPlane, Reach, set_depth, set_sides};

/// Writes the sides' entries of `matrix` (16 floats); the others stay.
///
/// # Safety
/// `matrix` has 16 writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_projection_sides(
    matrix: *mut f32,
    x_max: f32,
    y_max: f32,
    z_proj: f32,
    stereo: f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PROJECTION_SIDES);
    let m = unsafe { &mut *matrix.cast::<[f32; 16]>() };
    set_sides(
        m,
        Reach {
            x_max,
            y_max,
            z_proj,
            stereo,
        },
    );
}

/// Writes the depth entries of `matrix`; reads the sides' ones for a portal.
/// `portal` is null for an ordinary view, else the plane's normal and
/// distance (4 floats), then `axis` (9) and `origin` (3) of the camera.
///
/// # Safety
/// `matrix` has 16 writable floats; `portal`, `axis` and `origin`, unless
/// `portal` is null, have 4, 9 and 3 readable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_projection_depth(
    matrix: *mut f32,
    z_near: f32,
    z_far: f32,
    portal: *const f32,
    axis: *const f32,
    origin: *const f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PROJECTION_DEPTH);
    let m = unsafe { &mut *matrix.cast::<[f32; 16]>() };
    let portal = (!portal.is_null()).then(|| unsafe {
        let plane = *portal.cast::<[f32; 4]>();
        PortalPlane {
            normal: [plane[0], plane[1], plane[2]],
            dist: plane[3],
            axis: *axis.cast::<[[f32; 3]; 3]>(),
            origin: *origin.cast::<[f32; 3]>(),
        }
    });
    set_depth(m, z_near, z_far, portal);
}

/// The view through a box: writes all 16 entries of `matrix` and, for the
/// five box sides, 4 floats each (inward normal, then distance) to `planes`.
///
/// # Safety
/// `bounds` has 6 readable floats, `axis` 9 and `origin` 3; `matrix` has 16
/// writable floats and `planes` 20.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_projection_box(
    bounds: *const f32,
    axis: *const f32,
    origin: *const f32,
    matrix: *mut f32,
    planes: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PROJECTION_BOX);
    let view = unsafe {
        render::through_box(
            *bounds.cast::<[[f32; 3]; 2]>(),
            *axis.cast::<[[f32; 3]; 3]>(),
            *origin.cast::<[f32; 3]>(),
        )
    };
    unsafe { *matrix.cast::<[f32; 16]>() = view.matrix };
    let out = unsafe { &mut *planes.cast::<[[f32; 4]; 5]>() };
    for (out, (normal, dist)) in out.iter_mut().zip(view.planes) {
        *out = [normal[0], normal[1], normal[2], dist];
    }
}
