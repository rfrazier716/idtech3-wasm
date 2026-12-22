//! The sky box reach, called by `engine/code/renderergl2/tr_sky.c`
//! (RB_ClipSkyPolygons).
use render::SkyReach;

/// Writes to `out` the rectangle of each sky box side the triangles cover:
/// 6 minimum s, 6 minimum t, 6 maximum s, 6 maximum t.
///
/// # Safety
/// `eye` has 3 readable floats; `xyz` has `4 * n` readable floats where `n`
/// is above every entry of `indexes`, which has `count` readable entries;
/// `out` has 24 writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sky_reach(
    eye: *const f32,
    xyz: *const f32,
    vertexes: i32,
    indexes: *const u16,
    count: i32,
    out: *mut f32,
) {
    let eye = unsafe { *eye.cast::<[f32; 3]>() };
    let positions =
        unsafe { core::slice::from_raw_parts(xyz.cast::<[f32; 4]>(), vertexes.max(0) as usize) };
    let indexes = unsafe { core::slice::from_raw_parts(indexes, count.max(0) as usize) };
    let mut reach = SkyReach::default();
    reach.add_batch(eye, positions, indexes);
    let out = unsafe { &mut *out.cast::<[[[f32; 6]; 2]; 2]>() };
    *out = [reach.mins, reach.maxs];
}
