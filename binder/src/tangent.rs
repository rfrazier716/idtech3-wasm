//! Triangle surface frames, called by `tr_main.c` (`R_CalcTexDirs`, `R_CalcTangentSpace`).
use render::{VertexFrame, picture_axes};

/// # Safety
/// `s`, `t` have 3 writable floats; `a`, `b`, `c` 3 readable; `ua`, `ub`, `uc` 2.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn idt3_rs_picture_axes(
    s: *mut f32,
    t: *mut f32,
    a: *const f32,
    b: *const f32,
    c: *const f32,
    ua: *const f32,
    ub: *const f32,
    uc: *const f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PICTURE_AXES);
    let v = |p: *const f32| unsafe { *p.cast::<[f32; 3]>() };
    let u = |p: *const f32| unsafe { *p.cast::<[f32; 2]>() };
    let (along_s, along_t) = picture_axes([v(a), v(b), v(c)], [u(ua), u(ub), u(uc)]);
    unsafe {
        *s.cast::<[f32; 3]>() = along_s;
        *t.cast::<[f32; 3]>() = along_t;
    }
}

/// Returns the handedness.
///
/// # Safety
/// `tangent` has 3 writable floats, `bitangent` 3 or is null; `normal`, `s`, `t` 3 readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_vertex_frame(
    tangent: *mut f32,
    bitangent: *mut f32,
    normal: *const f32,
    s: *const f32,
    t: *const f32,
) -> f32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VERTEX_FRAME);
    let v = |p: *const f32| unsafe { *p.cast::<[f32; 3]>() };
    let frame = VertexFrame::at(v(normal), v(s), v(t));
    unsafe {
        *tangent.cast::<[f32; 3]>() = frame.tangent;
        if !bitangent.is_null() {
            *bitangent.cast::<[f32; 3]>() = frame.bitangent;
        }
    }
    frame.handedness
}
