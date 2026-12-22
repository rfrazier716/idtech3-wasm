//! The light at a point, called by `engine/code/renderergl2/tr_light_rust.c`.
//! Types mirror `tr_light_rust.h`.
use alloc::boxed::Box;
use core::mem::offset_of;
use core::{array, ptr, slice};

use render::{Lamp, Light, LightGrid, Sample, Spacing, Vec3};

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
    _drawing: [u32; 4],
}

// Asserted in tr_light_rust.h as well. (`idt3_light_t` is a `Light`.)
const _: () = assert!(size_of::<Layout>() == 48 && offset_of!(Layout, sines) == 44);
const _: () = assert!(size_of::<Light>() == 36 && offset_of!(Light, toward) == 24);
const _: () = assert!(size_of::<DynamicLight>() == 44 && offset_of!(DynamicLight, radius) == 24);

/// NULL if there are no samples.
///
/// # Safety
/// `layout` describes memory that can be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_light_new(layout: *const Layout) -> *mut LightGrid {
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
