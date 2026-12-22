//! Model level of detail, called by `tr_mesh.c` (`R_ComputeLOD`).
use render::{Detail, Lens};

/// The level (0 finest) of a model with `levels` levels.
///
/// # Safety
/// `bounds` has 6 readable floats (mins, maxs) and is only read when
/// `levels >= 2`; `at`, `eye`, `forward` have 3 and `projection` 16.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn idt3_rs_model_detail(
    levels: i32,
    scale: f32,
    bias: i32,
    bounds: *const f32,
    at: *const f32,
    eye: *const f32,
    forward: *const f32,
    projection: *const f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MODEL_DETAIL);
    let v = |p: *const f32| unsafe { *p.cast::<[f32; 3]>() };
    let lens = Lens {
        eye: v(eye),
        forward: v(forward),
        projection: unsafe { *projection.cast::<[f32; 16]>() },
    };
    let bounds = if levels >= 2 {
        unsafe { *bounds.cast::<[[f32; 3]; 2]>() }
    } else {
        [[0.0; 3]; 2]
    };
    Detail { scale, bias }.level(levels, &lens, bounds, v(at))
}
