//! The fog vectors of a surface, called by `tr_shade.c` (`ComputeFogValues`).
use render::{Fog, FogSpot};

/// Writes the distance vector (4 floats), the depth vector (4, only for a fog
/// with a surface: `plane` non-null) and the eye's depth.
///
/// # Safety
/// `model` has 16 readable floats; `origin`, `eye`, `view_origin` and
/// `view_forward` 3; `axes` 9; `plane` 4 unless null; `distance` and `depth`
/// have room for 4 floats, `eye_t` for 1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fog_values(
    model: *const f32,
    origin: *const f32,
    axes: *const f32,
    eye: *const f32,
    view_origin: *const f32,
    view_forward: *const f32,
    scale: f32,
    plane: *const f32,
    distance: *mut f32,
    depth: *mut f32,
    eye_t: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FOG_VALUES);
    let at = unsafe {
        FogSpot {
            model: *model.cast::<[f32; 16]>(),
            origin: *origin.cast::<[f32; 3]>(),
            axes: *axes.cast::<[[f32; 3]; 3]>(),
            eye: *eye.cast::<[f32; 3]>(),
            view_origin: *view_origin.cast::<[f32; 3]>(),
            view_forward: *view_forward.cast::<[f32; 3]>(),
        }
    };
    let fog = Fog {
        scale,
        plane: (!plane.is_null()).then(|| unsafe { *plane.cast::<[f32; 4]>() }),
    };
    let v = fog.vectors(&at);
    unsafe {
        *distance.cast::<[f32; 4]>() = v.distance;
        if let Some(d) = v.depth {
            *depth.cast::<[f32; 4]>() = d;
        }
        *eye_t = v.eye_t;
    }
}

/// Writes the fog's (s, t) for `count` points (`xyz`: 4 floats each, the fourth
/// unused) into `st` (2 floats each); `plane` is null for a fog without a surface.
///
/// # Safety
/// As `idt3_rs_fog_values` for the placement; `xyz` has `4 * count` readable
/// floats, `st` room for `2 * count`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fog_coords(
    model: *const f32,
    origin: *const f32,
    axes: *const f32,
    eye: *const f32,
    view_origin: *const f32,
    view_forward: *const f32,
    scale: f32,
    plane: *const f32,
    xyz: *const f32,
    count: i32,
    st: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FOG_COORDS);
    let count = usize::try_from(count).unwrap_or(0);
    let at = unsafe {
        FogSpot {
            model: *model.cast::<[f32; 16]>(),
            origin: *origin.cast::<[f32; 3]>(),
            axes: *axes.cast::<[[f32; 3]; 3]>(),
            eye: *eye.cast::<[f32; 3]>(),
            view_origin: *view_origin.cast::<[f32; 3]>(),
            view_forward: *view_forward.cast::<[f32; 3]>(),
        }
    };
    let fog = Fog {
        scale,
        plane: (!plane.is_null()).then(|| unsafe { *plane.cast::<[f32; 4]>() }),
    };
    let (points, out) = unsafe {
        (
            core::slice::from_raw_parts(xyz.cast::<[f32; 4]>(), count),
            core::slice::from_raw_parts_mut(st.cast::<[f32; 2]>(), count),
        )
    };
    fog.coords(&at, points, out);
}

/// Fades `count` RGB colors (RGBA bytes, alpha kept) by the fog at their (s, t),
/// the density read from `table` (`size` floats).
///
/// # Safety
/// `st` has `2 * count` readable floats, `colors` `4 * count` writable bytes,
/// `table` `size` readable floats, `size` at least 1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fog_fade(
    st: *const f32,
    count: i32,
    table: *const f32,
    size: i32,
    colors: *mut u8,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FOG_FADE);
    let count = usize::try_from(count).unwrap_or(0);
    let size = usize::try_from(size).unwrap_or(0);
    if size == 0 {
        return;
    }
    let (st, colors, table) = unsafe {
        (
            core::slice::from_raw_parts(st.cast::<[f32; 2]>(), count),
            core::slice::from_raw_parts_mut(colors.cast::<[u8; 4]>(), count),
            core::slice::from_raw_parts(table, size),
        )
    };
    render::Density(table).fade(st, colors);
}

/// The map's fog volumes as the renderer keeps them: `count` boxes (low and high
/// corner, 6 floats), one every `stride` floats from `first`.
///
/// # Safety
/// For `count` > 0, `first + i * stride` has 6 readable floats for each `i`
/// below `count`.
unsafe fn volumes(
    first: *const f32,
    count: i32,
    stride: i32,
) -> impl Iterator<Item = [[f32; 3]; 2]> {
    let count = usize::try_from(count).unwrap_or(0);
    let stride = usize::try_from(stride).unwrap_or(0);
    (0..count).map(move |i| unsafe { *first.add(i * stride).cast::<[[f32; 3]; 2]>() })
}

/// Which fog volume holds the ball at `center`: 1 for the first volume given,
/// 0 for none. Called for sprites and MD3/MDR frames.
///
/// # Safety
/// `center` has 3 readable floats; the volumes as for `volumes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fog_holding_ball(
    center: *const f32,
    radius: f32,
    first: *const f32,
    count: i32,
    stride: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FOG_HOLDING_BALL);
    let ball = render::Extent::Ball {
        center: unsafe { *center.cast::<[f32; 3]>() },
        radius,
    };
    render::fog_holding(unsafe { volumes(first, count, stride) }, &ball) as i32
}

/// Which fog volume holds the ball around a model frame's box (`frame`: low
/// and high corner, 6 floats) placed at `origin`. Called for IQM frames.
///
/// # Safety
/// `origin` has 3 readable floats, `frame` 6; the volumes as for `volumes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fog_holding_frame(
    origin: *const f32,
    frame: *const f32,
    first: *const f32,
    count: i32,
    stride: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FOG_HOLDING_FRAME);
    let ball = unsafe {
        render::Extent::ball_around(
            *origin.cast::<[f32; 3]>(),
            *frame.cast::<[[f32; 3]; 2]>(),
            |x| sqrtf(x),
        )
    };
    render::fog_holding(unsafe { volumes(first, count, stride) }, &ball) as i32
}

/// Which fog volume holds the box around a polygon's `corners` points (3 floats
/// each, one every `corner_stride` floats from `xyz`); 0 without corners.
///
/// # Safety
/// `xyz + i * corner_stride` has 3 readable floats for each `i` below
/// `corners`; the volumes as for `volumes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_fog_holding_poly(
    xyz: *const f32,
    corners: i32,
    corner_stride: i32,
    first: *const f32,
    count: i32,
    stride: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_FOG_HOLDING_POLY);
    let n = usize::try_from(corners).unwrap_or(0);
    let step = usize::try_from(corner_stride).unwrap_or(0);
    let points = (0..n).map(|i| unsafe { *xyz.add(i * step).cast::<[f32; 3]>() });
    render::Extent::span_of(points).map_or(0, |span| {
        render::fog_holding(unsafe { volumes(first, count, stride) }, &span) as i32
    })
}

unsafe extern "C" {
    // The platform's (musl in the product); VectorLength roots in double and
    // stores in single, which is sqrtf.
    safe fn sqrtf(x: f32) -> f32;
}
