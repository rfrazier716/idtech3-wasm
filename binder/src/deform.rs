//! Vertex deformation, called by `engine/code/renderergl2/tr_shade_calc.c`.
use render::{Clock, Deform, Noise, TABLE_SIZE, Table, Wave, Wiggle};

const WAVE: i32 = 0;
const BULGE: i32 = 1;
const MOVE: i32 = 2;

/// Deforms the `count` vertices of the batch in place.
///
/// `params` are 12 floats: wave `base, amplitude, phase, frequency`, `spread`,
/// bulge `width, height, speed`, move vector `x, y, z` (the 12th is spare).
/// Returns 0, or -1 for an unknown `kind` (the vertices are then untouched).
///
/// # Safety
/// `params` has 12 readable floats, `table` 1024, `xyz` `4 * count` writable
/// floats, `normal` `4 * count` readable int16, `st` `2 * count` readable
/// floats; none of them overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_deform(
    kind: i32,
    params: *const f32,
    shader_time: f64,
    scene_ms: i32,
    table: *const f32,
    count: i32,
    xyz: *mut f32,
    normal: *const i16,
    st: *const f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_DEFORM);
    let p = unsafe { &*params.cast::<[f32; 12]>() };
    let wave = Wave {
        base: p[0],
        amplitude: p[1],
        phase: p[2],
        frequency: p[3],
    };
    let deform = match kind {
        WAVE => Deform::Wave { wave, spread: p[4] },
        BULGE => Deform::Bulge {
            width: p[5],
            height: p[6],
            speed: p[7],
        },
        MOVE => Deform::Move {
            wave,
            vector: [p[8], p[9], p[10]],
        },
        _ => return -1,
    };
    let n = count.max(0) as usize;
    if n == 0 {
        return 0;
    }
    let table: &Table = unsafe { &*table.cast::<[f32; TABLE_SIZE]>() };
    let positions = unsafe { core::slice::from_raw_parts_mut(xyz.cast::<[f32; 4]>(), n) };
    let normals = unsafe { core::slice::from_raw_parts(normal.cast::<[i16; 4]>(), n) };
    let st = unsafe { core::slice::from_raw_parts(st.cast::<[f32; 2]>(), n) };
    let clock = Clock {
        shader: shader_time,
        scene_ms,
    };
    deform.apply(clock, table, positions, normals, st);
    0
}

/// `deformVertexes normal`: rewrites the `count` packed normals of the batch
/// from the noise field.
///
/// # Safety
/// `field` is the live noise field of `tr_noise.c`; `xyz` has `4 * count`
/// readable floats and `normal` `4 * count` writable int16; they do not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_deform_normals(
    field: *const Noise,
    amplitude: f32,
    frequency: f32,
    shader_time: f64,
    count: i32,
    xyz: *const f32,
    normal: *mut i16,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_DEFORM_NORMALS);
    let n = count.max(0) as usize;
    if n == 0 {
        return;
    }
    let noise = unsafe { &*field };
    let positions = unsafe { core::slice::from_raw_parts(xyz.cast::<[f32; 4]>(), n) };
    let normals = unsafe { core::slice::from_raw_parts_mut(normal.cast::<[i16; 4]>(), n) };
    Wiggle {
        amplitude,
        frequency,
    }
    .apply(noise, shader_time, positions, normals);
}
