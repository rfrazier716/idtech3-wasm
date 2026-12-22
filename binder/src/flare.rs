//! Flare sighting, called by `engine/code/renderergl2/tr_flares.c`
//! (RB_AddFlare).
use render::{Viewpoint, sight};

/// Whether a flare point is wanted, and where. `normal` may be null (no
/// facing). `viewport` is left, bottom, width, height. On a yes (1) writes
/// `out`: window x, window y, eye depth, fade. Returns 0 for no, `out`
/// untouched.
///
/// # Safety
/// `point`, `origin` 3 floats, `normal` null or 3, `model` and `projection` 16
/// floats, `viewport` 4 ints, all readable; `out` 4 writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_flare_sight(
    point: *const f32,
    normal: *const f32,
    origin: *const f32,
    model: *const f32,
    projection: *const f32,
    viewport: *const i32,
    out: *mut f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FLARE_SIGHT);
    let view = Viewpoint {
        origin: unsafe { *origin.cast::<[f32; 3]>() },
        model: unsafe { &*model.cast::<[f32; 16]>() },
        projection: unsafe { &*projection.cast::<[f32; 16]>() },
        viewport: unsafe { *viewport.cast::<[i32; 4]>() },
    };
    let facing = (!normal.is_null()).then(|| unsafe { *normal.cast::<[f32; 3]>() });
    match sight(unsafe { *point.cast::<[f32; 3]>() }, facing, &view) {
        Some(s) => {
            unsafe { *out.cast::<[f32; 4]>() = [s.window[0], s.window[1], s.eye_depth, s.fade] };
            1
        }
        None => 0,
    }
}
