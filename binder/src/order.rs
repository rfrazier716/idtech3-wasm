//! Draw surface order, called by `tr_main.c` (`R_SortDrawSurfs`).
use core::ffi::c_void;

/// `drawSurf_t` of renderergl2: sort key, cubemap index, surface pointer.
#[repr(C)]
struct DrawSurf {
    sort: u32,
    _cubemap: i32,
    _surface: *mut c_void,
}

/// Orders `count` draw surfaces by their sort key, equal keys keeping their order.
///
/// # Safety
/// `surfs` has `count` initialized `drawSurf_t`, owned by the caller for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_draw_order(surfs: *mut c_void, count: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_DRAW_ORDER);
    if surfs.is_null() || count <= 1 {
        return;
    }
    let list = unsafe { core::slice::from_raw_parts_mut(surfs.cast::<DrawSurf>(), count as usize) };
    render::draw_order(list, |s| s.sort);
}
