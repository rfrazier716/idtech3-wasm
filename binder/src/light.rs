//! The light at a point, called by `engine/code/renderergl2/tr_light_rust.c`.
//! Types mirror `tr_light_rust.h`.
use alloc::boxed::Box;
use core::mem::offset_of;
use core::{array, ptr, slice};

use render::{
    Lamp, Light, LightGrid, Placement, Sample, Spacing, Vec3, lamps_near_box, nearest_probe,
};

/// `idt3_light_layout_t`
#[repr(C)]
pub struct Layout {
    origin: Vec3,
    cells_per_unit: Vec3,
    count: [i32; 3],
    samples: *const [u8; 8],
    fine_colors: *const [[u16; 3]; 2],
    sines: *const [f32; 1024],
}

/// `dlight_t`
#[repr(C)]
pub struct DynamicLight {
    origin: Vec3,
    color: Vec3,
    radius: f32,
    /// `origin` in the space of the body being drawn.
    transformed: Vec3,
    _additive: i32,
}

// Asserted in tr_light_rust.h as well. (`idt3_light_t` is a `Light`.)
const _: () = assert!(size_of::<Layout>() == 48 && offset_of!(Layout, sines) == 44);
const _: () = assert!(size_of::<Light>() == 36 && offset_of!(Light, toward) == 24);
const _: () = assert!(size_of::<DynamicLight>() == 44 && offset_of!(DynamicLight, radius) == 24);
const _: () = assert!(offset_of!(DynamicLight, transformed) == 28);

/// NULL if there are no samples.
///
/// # Safety
/// `layout` describes memory that can be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_light_new(layout: *const Layout) -> *mut LightGrid {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHT_NEW);
    let layout = unsafe { &*layout };
    if layout.count.iter().any(|&n| n <= 0) {
        return ptr::null_mut();
    }
    let count = layout.count.map(|n| n as u32);
    let total = count.iter().product::<u32>() as usize;
    let samples = unsafe { slice::from_raw_parts(layout.samples, total) };
    let fine = (!layout.fine_colors.is_null())
        .then(|| unsafe { slice::from_raw_parts(layout.fine_colors, total) });
    let samples =
        samples
            .iter()
            .enumerate()
            .map(|(i, &[r, g, b, red, green, blue, down, around])| {
                let coarse = [[r, g, b], [red, green, blue]].map(|color| color.map(u16::from));
                let [ambient, directed] = fine.map_or(coarse, |fine| fine[i]);
                Sample {
                    ambient,
                    directed,
                    angles: [down, around],
                }
            });
    let color_unit = if fine.is_some() { 257.0 } else { 1.0 };
    let sines = unsafe { &*layout.sines };
    let spacing = Spacing {
        origin: layout.origin,
        cells_per_unit: layout.cells_per_unit,
        count,
    };
    LightGrid::new(
        spacing,
        samples.collect(),
        color_unit,
        array::from_fn(|i| sines[i * 4]),
    )
    .map_or(ptr::null_mut(), |grid| Box::into_raw(Box::new(grid)))
}

/// # Safety
/// `grid` is from `idt3_rs_light_new` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_light_free(grid: *mut LightGrid) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHT_FREE);
    drop(unsafe { Box::from_raw(grid) });
}

/// # Safety
/// `grid` is live, `point` can be read and `light` written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_light_at(
    grid: *const LightGrid,
    point: *const Vec3,
    light: *mut Light,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHT_AT);
    unsafe { light.write((*grid).at(*point)) };
}

/// # Safety
/// `grid` is live, `point` and `normal` can be read and `toward` written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_light_toward(
    grid: *const LightGrid,
    point: *const Vec3,
    normal: *const Vec3,
    toward: *mut Vec3,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHT_TOWARD);
    unsafe { toward.write((*grid).toward(*point, *normal)) };
}

/// # Safety
/// `light` can be read and written, `point` and `count` lamps can be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_light_add_lamps(
    light: *mut Light,
    least: f32,
    point: *const Vec3,
    lamps: *const DynamicLight,
    count: u32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHT_ADD_LAMPS);
    let lamps = (0..count as usize).map(|i| {
        let lamp = unsafe { &*lamps.add(i) };
        Lamp {
            at: lamp.origin,
            color: lamp.color,
            radius: lamp.radius,
        }
    });
    unsafe { light.write((*light).with_lamps(least, *point, lamps)) };
}

/// Puts the place of each of `count` lamps, in the space of the body at
/// `origin` turned by `axis`, into its `transformed`.
///
/// # Safety
/// `lamps` has `count` writable lamps; `origin` 3 and `axis` 9 floats can be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_lights_place(
    lamps: *mut DynamicLight,
    count: i32,
    origin: *const Vec3,
    axis: *const [Vec3; 3],
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHTS_PLACE);
    let lamps = unsafe { lamps_of(lamps, count) };
    let body = unsafe { placement(origin, axis) };
    for lamp in lamps {
        lamp.transformed = body.local(lamp.origin);
    }
}

/// Places the lamps as [`idt3_rs_lights_place`] does, then answers which of
/// them may reach `bounds` (least, then most corner, in the body's space):
/// one bit per lamp.
///
/// # Safety
/// As `idt3_rs_lights_place`, and `bounds` has 6 floats that can be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_lights_near_box(
    lamps: *mut DynamicLight,
    count: i32,
    origin: *const Vec3,
    axis: *const [Vec3; 3],
    bounds: *const [Vec3; 2],
) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_LIGHTS_NEAR_BOX);
    unsafe { idt3_rs_lights_place(lamps, count, origin, axis) };
    let lamps = unsafe { lamps_of(lamps, count) };
    lamps_near_box(
        unsafe { *bounds },
        lamps.iter().map(|lamp| (lamp.transformed, lamp.radius)),
    )
}

/// # Safety
/// `lamps` has `count` writable lamps, or `count` is not above zero.
unsafe fn lamps_of<'a>(lamps: *mut DynamicLight, count: i32) -> &'a mut [DynamicLight] {
    match usize::try_from(count) {
        Ok(count) if count > 0 => unsafe { slice::from_raw_parts_mut(lamps, count) },
        _ => &mut [],
    }
}

/// # Safety
/// `origin` 3 and `axis` 9 floats can be read.
unsafe fn placement(origin: *const Vec3, axis: *const [Vec3; 3]) -> Placement {
    unsafe {
        Placement {
            origin: *origin,
            axis: *axis,
        }
    }
}

/// `count` probes, the first one's place at `first`, the next ones `stride`
/// bytes further on each. Returns the nearest to `point`, counted from 1, or 0.
///
/// # Safety
/// `point` can be read, and so can the place of each of the `count` probes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_probe_nearest(
    first: *const Vec3,
    stride: usize,
    count: i32,
    point: *const Vec3,
    within: f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PROBE_NEAREST);
    let places = (0..usize::try_from(count).unwrap_or(0))
        .map(|i| unsafe { first.byte_add(i * stride).read_unaligned() });
    nearest_probe(unsafe { *point }, within, places) as i32
}
