//! Texture motion, called by `engine/code/renderergl2/tr_shade_calc.c`.
use render::{Motion, Table, Wave};

/// Which `tcMod` (`params` as each uses them: scroll and scale `[s, t]`,
/// stretch `[base, amplitude, phase, frequency]`, transform `[m00, m01, m10,
/// m11, shift s, shift t]`, rotate `[degrees per second]`).
const SCROLL: i32 = 0;
const SCALE: i32 = 1;
const STRETCH: i32 = 2;
const TRANSFORM: i32 = 3;
const ROTATE: i32 = 4;

/// Writes the 6 floats of the matrix to `out`; returns 0, or -1 for an
/// unknown `kind` (then `out` is untouched).
///
/// # Safety
/// `params` has 6 readable floats, `table` 1024 (or is not read for scroll,
/// scale and transform, and may be null there), `out` 6 writable floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_texmotion(
    kind: i32,
    params: *const f32,
    time: f64,
    table: *const f32,
    out: *mut f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_TEXMOTION);
    let p = unsafe { &*params.cast::<[f32; 6]>() };
    let motion = match kind {
        SCROLL => Motion::Scroll([p[0], p[1]]),
        SCALE => Motion::Scale([p[0], p[1]]),
        STRETCH => Motion::Stretch(Wave {
            base: p[0],
            amplitude: p[1],
            phase: p[2],
            frequency: p[3],
        }),
        TRANSFORM => Motion::Transform {
            matrix: [[p[0], p[1]], [p[2], p[3]]],
            shift: [p[4], p[5]],
        },
        ROTATE => Motion::Rotate(p[0]),
        _ => return -1,
    };
    static EMPTY: Table = [0.0; render::TABLE_SIZE];
    let table = if table.is_null() {
        &EMPTY
    } else {
        unsafe { &*table.cast::<Table>() }
    };
    unsafe { out.cast::<[f32; 6]>().write(motion.matrix(time, table)) };
    0
}

/// `kind` of [`idt3_rs_wave`]: the raw value, the value held to 0..=1 (alpha
/// waves), and the value times `identity_light` held to 0..=1 (color waves).
const WAVE_VALUE: i32 = 0;
const WAVE_ALPHA: i32 = 1;
const WAVE_GLOW: i32 = 2;

/// One waveform of a stage or deform, at shader time `time`.
/// Returns 0.0 for an unknown `kind`.
///
/// # Safety
/// `params` has 4 readable floats (`base, amplitude, phase, frequency`),
/// `table` 1024.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_wave(
    kind: i32,
    params: *const f32,
    time: f64,
    table: *const f32,
    identity_light: f32,
) -> f32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_WAVE);
    let p = unsafe { &*params.cast::<[f32; 4]>() };
    let table = unsafe { &*table.cast::<Table>() };
    let wave = Wave {
        base: p[0],
        amplitude: p[1],
        phase: p[2],
        frequency: p[3],
    };
    match kind {
        WAVE_VALUE => wave.raw(time, table),
        WAVE_ALPHA => wave.alpha(time, table),
        WAVE_GLOW => wave.glow(time, table, identity_light),
        _ => 0.0,
    }
}
