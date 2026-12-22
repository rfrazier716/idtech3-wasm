//! The sky box, called by `engine/code/renderergl2/tr_sky.c`: its reach
//! (RB_ClipSkyPolygons), its points (MakeSkyVec) and its cloud layers
//! (FillCloudBox).
use render::{BatchFull, CloudBatch, CloudCoords, SkyPoint, SkyReach, cloud_coords};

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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SKY_REACH);
    let eye = unsafe { *eye.cast::<[f32; 3]>() };
    let positions =
        unsafe { core::slice::from_raw_parts(xyz.cast::<[f32; 4]>(), vertexes.max(0) as usize) };
    let indexes = unsafe { core::slice::from_raw_parts(indexes, count.max(0) as usize) };
    let mut reach = SkyReach::default();
    reach.add_batch(eye, positions, indexes);
    let out = unsafe { &mut *out.cast::<[[[f32; 6]; 2]; 2]>() };
    *out = [reach.mins, reach.maxs];
}

/// Writes the point of a sky box side at grid position (`s`, `t`) to `xyz`,
/// and, when `st` is not null, its picture coordinate.
///
/// # Safety
/// `xyz` has 3 writable floats; `st` is null or has 2 writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sky_point(
    s: f32,
    t: f32,
    side: i32,
    z_far: f32,
    edge_low: f32,
    edge_high: f32,
    st: *mut f32,
    xyz: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SKY_POINT);
    let p = SkyPoint::at(
        side.clamp(0, 5) as usize,
        s,
        t,
        z_far,
        (edge_low, edge_high),
    );
    unsafe { *xyz.cast::<[f32; 3]>() = p.xyz };
    if !st.is_null() {
        unsafe { *st.cast::<[f32; 2]>() = p.st };
    }
}

/// Puts one cloud layer of the sky into the draw batch (FillCloudBox): the
/// covered grid positions of the five upper sky box sides, as seen from
/// `eye`, with their cloud coordinates from `coords`, and, when
/// `with_indexes`, their triangles. `reach` holds the 24 floats of
/// `idt3_rs_sky_reach` and is widened to whole grid steps in place. Writes
/// the vertex and index counts added to `added`, or returns 0 when the batch
/// would be full (nothing then counts as added).
///
/// # Safety
/// `eye` has 3 readable floats; `coords` has `6 * 9 * 9 * 2` readable floats;
/// `reach` has 24 readable and writable floats; `xyz` has `4 * room`, `st`
/// `2 * room` and `indexes` `index_room` writable entries; `added` has 2
/// writable ints; nothing overlaps.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn idt3_rs_sky_clouds(
    eye: *const f32,
    z_far: f32,
    coords: *const f32,
    reach: *mut f32,
    with_indexes: i32,
    first: i32,
    room: i32,
    xyz: *mut f32,
    st: *mut f32,
    indexes: *mut u16,
    index_room: i32,
    added: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SKY_CLOUDS);
    let room = room.max(0) as usize;
    let eye = unsafe { *eye.cast::<[f32; 3]>() };
    let coords = unsafe { &*coords.cast::<CloudCoords>() };
    let cell = unsafe { &mut *reach.cast::<[[[f32; 6]; 2]; 2]>() };
    let mut sky = SkyReach {
        mins: cell[0],
        maxs: cell[1],
    };
    let mut batch = unsafe {
        CloudBatch {
            first: first as u32,
            room,
            positions: core::slice::from_raw_parts_mut(xyz.cast::<[f32; 4]>(), room),
            st: core::slice::from_raw_parts_mut(st.cast::<[f32; 2]>(), room),
            indexes: core::slice::from_raw_parts_mut(indexes, index_room.max(0) as usize),
        }
    };
    let result = sky.clouds(coords, eye, z_far, with_indexes != 0, &mut batch);
    *cell = [sky.mins, sky.maxs];
    match result {
        Ok((v, n)) => {
            unsafe { *added.cast::<[i32; 2]>() = [v as i32, n as i32] };
            1
        }
        Err(BatchFull) => 0,
    }
}

unsafe extern "C" {
    // The platform's (musl in the product), as R_InitSkyTexCoords's were.
    safe fn sqrt(x: f64) -> f64;
    safe fn acos(x: f64) -> f64;
}

/// Works out the cloud coordinate of every sky box grid position for a cloud
/// layer `height` up (R_InitSkyTexCoords), into `out`: 6 sides of 9 rows of 9
/// positions of 2 floats.
///
/// # Safety
/// `out` has `6 * 9 * 9 * 2` writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sky_cloud_coords(height: f32, out: *mut f32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SKY_CLOUD_COORDS);
    unsafe { *out.cast::<CloudCoords>() = cloud_coords(height, |x| sqrt(x), |x| acos(x)) };
}
