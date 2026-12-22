//! BSP collision and visibility, called by `engine/code/qcommon/cm_rust.c`.
//!
//! C owns the opaque `*mut World` handle for the process lifetime and raises
//! any `Com_Error` after Rust returns a structured `CMError`. Layouts and error
//! codes mirror `engine/code/qcommon/cm_rust.h`.
use alloc::boxed::Box;
use core::mem::offset_of;
use core::ptr;

use collision::{
    AreaError, Bounds, DebugSurface, Effort, GridError, HandleError, LoadError, Oddity, PatchError,
    Pose, Rules, Scratch, Space, Sweep, Trace, Vec3,
};
use formats::bsp::{self, Lump};

/// Opaque collision state held by `cm_rust.c`.
pub struct World {
    space: Space,
    scratch: Scratch,
    debug_surface: Option<DebugSurface>,
}

/// `cplane_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CPlane {
    normal: [f32; 3],
    dist: f32,
    plane_type: u8,
    signbits: u8,
    pad: [u8; 2],
}

/// `trace_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CTrace {
    allsolid: i32,
    startsolid: i32,
    fraction: f32,
    endpos: [f32; 3],
    plane: CPlane,
    surface_flags: i32,
    contents: i32,
    entity_num: i32,
}

/// `idt3_cm_effort_t`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CEffort {
    traces: u32,
    brush_traces: u32,
    patch_traces: u32,
    point_lookups: u32,
}

/// `idt3_cm_error_t`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CMError {
    code: i32,
    a: i32,
    b: i32,
    c: i32,
}

/// `idt3_cm_rules_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CMRules {
    no_curves: i32,
    point_curve_clip: i32,
    record_debug: i32,
}

/// `idt3_cm_debug_poly_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CDebugPoly {
    color: i32,
    num_points: i32,
    points: *const f32,
}

// Asserted in engine/code/qcommon/cm_rust.h as well.
const _: () = assert!(
    size_of::<CPlane>() == 20
        && offset_of!(CPlane, dist) == 12
        && offset_of!(CPlane, plane_type) == 16
        && offset_of!(CPlane, signbits) == 17
);
const _: () = assert!(
    size_of::<CTrace>() == 56
        && offset_of!(CTrace, endpos) == 12
        && offset_of!(CTrace, plane) == 24
        && offset_of!(CTrace, surface_flags) == 44
        && offset_of!(CTrace, contents) == 48
        && offset_of!(CTrace, entity_num) == 52
);
const _: () = assert!(size_of::<CEffort>() == 16 && offset_of!(CEffort, point_lookups) == 12);
const _: () = assert!(size_of::<CMError>() == 16 && offset_of!(CMError, c) == 12);
const _: () = assert!(size_of::<CMRules>() == 12 && offset_of!(CMRules, record_debug) == 8);
const _: () = assert!(size_of::<CDebugPoly>() == 12 && offset_of!(CDebugPoly, points) == 8);

// `IDT3_CM_ERR_*` in engine/code/qcommon/cm_rust.h
const ERR_OK: i32 = 0;
const ERR_VERSION: i32 = 1;
const ERR_CUTOFF: i32 = 2;
const ERR_FUNNY_SHADERS: i32 = 3;
const ERR_FUNNY_SUBMODELS: i32 = 4;
const ERR_FUNNY_LUMP: i32 = 5;
const ERR_NO_SHADERS: i32 = 6;
const ERR_NO_LEAFS: i32 = 7;
const ERR_NO_PLANES: i32 = 8;
const ERR_NO_MODELS: i32 = 9;
const ERR_NO_NODES: i32 = 10;
const ERR_MAX_SUBMODELS: i32 = 11;
const ERR_BAD_BRUSHSIDE_SHADER: i32 = 12;
const ERR_BAD_BRUSH_SHADER: i32 = 13;
const ERR_BAD_REF: i32 = 14;
const ERR_MAX_PATCH_VERTS: i32 = 15;
const ERR_PATCH_BAD_PARAMS: i32 = 16;
const ERR_PATCH_EVEN: i32 = 17;
const ERR_PATCH_GRID_SIZE: i32 = 18;
const ERR_MAX_PATCH_PLANES: i32 = 19;
const ERR_MAX_FACETS: i32 = 20;
const ERR_BAD_HANDLE_NEG: i32 = 21;
const ERR_BAD_HANDLE_RANGE: i32 = 22;
const ERR_BAD_HANDLE_HIGH: i32 = 23;
const ERR_BAD_INDEX: i32 = 24;
const ERR_AREA_RANGE: i32 = 25;
const ERR_AREA_NEG_REF: i32 = 26;

impl From<Effort> for CEffort {
    fn from(e: Effort) -> Self {
        Self {
            traces: e.traces,
            brush_traces: e.brush_traces,
            patch_traces: e.patch_traces,
            point_lookups: e.point_lookups,
        }
    }
}

impl From<Trace> for CTrace {
    fn from(t: Trace) -> Self {
        Self {
            allsolid: i32::from(t.all_solid),
            startsolid: i32::from(t.start_solid),
            fraction: t.fraction,
            endpos: t.end_pos.0,
            plane: CPlane {
                normal: t.plane.normal.0,
                dist: t.plane.dist,
                plane_type: t.plane.plane_type,
                signbits: t.plane.sign_mask,
                pad: [0, 0],
            },
            surface_flags: t.surface_flags,
            contents: t.contents,
            entity_num: t.entity_num,
        }
    }
}

fn encode_load_error(err: LoadError) -> CMError {
    match err {
        LoadError::Format(bsp::Error::Version(v)) => CMError {
            code: ERR_VERSION,
            a: v,
            b: 0,
            c: 0,
        },
        LoadError::Format(bsp::Error::CutOff) | LoadError::BadVisibility => CMError {
            code: ERR_CUTOFF,
            ..CMError::default()
        },
        LoadError::Format(bsp::Error::UnevenSize(Lump::Shaders)) => CMError {
            code: ERR_FUNNY_SHADERS,
            ..CMError::default()
        },
        LoadError::Format(bsp::Error::UnevenSize(Lump::Models)) => CMError {
            code: ERR_FUNNY_SUBMODELS,
            ..CMError::default()
        },
        LoadError::Format(bsp::Error::UnevenSize(_)) => CMError {
            code: ERR_FUNNY_LUMP,
            ..CMError::default()
        },
        LoadError::EmptyLump(Lump::Shaders) => CMError {
            code: ERR_NO_SHADERS,
            ..CMError::default()
        },
        LoadError::EmptyLump(Lump::Leaves) => CMError {
            code: ERR_NO_LEAFS,
            ..CMError::default()
        },
        LoadError::EmptyLump(Lump::Planes) => CMError {
            code: ERR_NO_PLANES,
            ..CMError::default()
        },
        LoadError::EmptyLump(Lump::Models) => CMError {
            code: ERR_NO_MODELS,
            ..CMError::default()
        },
        LoadError::EmptyLump(Lump::Nodes) => CMError {
            code: ERR_NO_NODES,
            ..CMError::default()
        },
        LoadError::EmptyLump(_) | LoadError::BadReference(_) => CMError {
            code: ERR_BAD_REF,
            ..CMError::default()
        },
        LoadError::TooManySubmodels => CMError {
            code: ERR_MAX_SUBMODELS,
            ..CMError::default()
        },
        LoadError::BadBrushSideShader(s) => CMError {
            code: ERR_BAD_BRUSHSIDE_SHADER,
            a: s,
            b: 0,
            c: 0,
        },
        LoadError::BadBrushShader(s) => CMError {
            code: ERR_BAD_BRUSH_SHADER,
            a: s,
            b: 0,
            c: 0,
        },
        LoadError::TooManyPatchVerts => CMError {
            code: ERR_MAX_PATCH_VERTS,
            ..CMError::default()
        },
        LoadError::Patch(PatchError::Grid(GridError::TooSmall { width, height })) => CMError {
            code: ERR_PATCH_BAD_PARAMS,
            a: width,
            b: height,
            c: 0,
        },
        LoadError::Patch(PatchError::Grid(GridError::EvenSize)) => CMError {
            code: ERR_PATCH_EVEN,
            ..CMError::default()
        },
        LoadError::Patch(PatchError::Grid(GridError::TooLarge)) => CMError {
            code: ERR_PATCH_GRID_SIZE,
            ..CMError::default()
        },
        LoadError::Patch(PatchError::TooManyPlanes) => CMError {
            code: ERR_MAX_PATCH_PLANES,
            ..CMError::default()
        },
        LoadError::Patch(PatchError::TooManyFacets) => CMError {
            code: ERR_MAX_FACETS,
            ..CMError::default()
        },
    }
}

fn encode_handle_error(err: HandleError) -> CMError {
    match err {
        HandleError::Negative(h) => CMError {
            code: ERR_BAD_HANDLE_NEG,
            a: h,
            b: 0,
            c: 0,
        },
        HandleError::MissingSubModel {
            num_submodels,
            handle,
        } => CMError {
            code: ERR_BAD_HANDLE_RANGE,
            a: num_submodels as i32,
            b: handle,
            c: 256,
        },
        HandleError::AboveMax(adjusted) => CMError {
            code: ERR_BAD_HANDLE_HIGH,
            a: adjusted,
            b: 0,
            c: 0,
        },
    }
}

fn encode_area_error(err: AreaError) -> CMError {
    match err {
        AreaError::OutOfRange => CMError {
            code: ERR_AREA_RANGE,
            ..CMError::default()
        },
        AreaError::NegativePortalCount => CMError {
            code: ERR_AREA_NEG_REF,
            ..CMError::default()
        },
    }
}

/// # Safety
/// `p` is either null (meaning `[0, 0, 0]`) or readable for 3 floats.
unsafe fn read_vec3(p: *const f32) -> Vec3 {
    if p.is_null() {
        Vec3::ZERO
    } else {
        unsafe { Vec3([*p, *p.add(1), *p.add(2)]) }
    }
}

/// # Safety
/// `axes` is either null or readable for 9 floats (3 row vectors `[forward, -right, up]`).
unsafe fn read_axes(axes: *const f32) -> Option<[Vec3; 3]> {
    if axes.is_null() {
        None
    } else {
        unsafe {
            Some([
                Vec3([*axes, *axes.add(1), *axes.add(2)]),
                Vec3([*axes.add(3), *axes.add(4), *axes.add(5)]),
                Vec3([*axes.add(6), *axes.add(7), *axes.add(8)]),
            ])
        }
    }
}

/// # Safety
/// `out` is writable for 3 floats.
unsafe fn write_vec3(out: *mut f32, v: Vec3) {
    unsafe {
        *out = v[0];
        *out.add(1) = v[1];
        *out.add(2) = v[2];
    }
}

/// # Safety
/// `out` is writable if non-null.
unsafe fn write_error(out: *mut CMError, err: CMError) {
    if !out.is_null() {
        unsafe { out.write(err) };
    }
}

/// # Safety
/// `out` is writable if non-null.
unsafe fn write_effort(out: *mut CEffort, effort: Effort) {
    if !out.is_null() {
        unsafe { out.write(effort.into()) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_cm_new() -> *mut World {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_NEW);
    Box::into_raw(Box::new(World {
        space: Space::new(),
        scratch: Scratch::new(),
        debug_surface: None,
    }))
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `data` is readable for `length` bytes (or `length == 0`);
/// `error` is writable if non-null; `oddities` is writable for 5 `u32`s if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_load(
    world: *mut World,
    data: *const u8,
    length: usize,
    error: *mut CMError,
    oddities: *mut u32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_LOAD);
    let world = unsafe { &mut *world };
    world.debug_surface = None;
    let slice = if length == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(data, length) }
    };
    match world.space.load(slice, &mut world.scratch) {
        Ok(report) => {
            if !oddities.is_null() {
                let mut counts = [0_u32; 5];
                for o in report.oddities {
                    let idx = match o {
                        Oddity::UnresolvableGridPlane => 0,
                        Oddity::MixedBorderSides => 1,
                        Oddity::TooManyBevels => 2,
                        Oddity::DuplicateBevel => 3,
                        Oddity::InvalidBevel => 4,
                    };
                    counts[idx] = counts[idx].saturating_add(1);
                }
                unsafe { ptr::copy_nonoverlapping(counts.as_ptr(), oddities, 5) };
            }
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                )
            };
            1
        }
        Err(err) => {
            unsafe { write_error(error, encode_load_error(err)) };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_clear(world: *mut World) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_CLEAR);
    let world = unsafe { &mut *world };
    world.space.clear();
    world.debug_surface = None;
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; non-null output pointers are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_counts(
    world: *const World,
    clusters: *mut i32,
    submodels: *mut i32,
    areas: *mut i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_COUNTS);
    let world = unsafe { &*world };
    if !clusters.is_null() {
        unsafe { clusters.write(world.space.cluster_count() as i32) };
    }
    if !submodels.is_null() {
        unsafe { submodels.write(world.space.submodel_count() as i32) };
    }
    if !areas.is_null() {
        unsafe { areas.write(world.space.area_count() as i32) };
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `error` is writable if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_inline_model(
    world: *const World,
    index: i32,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_INLINE_MODEL);
    let world = unsafe { &*world };
    match world.space.submodel_handle(index) {
        Ok(h) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                )
            };
            h
        }
        Err(_) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_BAD_INDEX,
                        ..CMError::default()
                    },
                )
            };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `mins` and `maxs` are readable for 3 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_temp_box(
    world: *mut World,
    mins: *const f32,
    maxs: *const f32,
    capsule: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_TEMP_BOX);
    let world = unsafe { &mut *world };
    let bounds = Bounds {
        mins: unsafe { read_vec3(mins) },
        maxs: unsafe { read_vec3(maxs) },
    };
    world.space.set_temp_box(bounds, capsule != 0).handle()
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `mins` and `maxs` are writable for 3 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_model_bounds(
    world: *const World,
    handle: i32,
    mins: *mut f32,
    maxs: *mut f32,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_MODEL_BOUNDS);
    let world = unsafe { &*world };
    match world.space.bounds_of(handle) {
        Ok(bounds) => {
            unsafe {
                write_vec3(mins, bounds.mins);
                write_vec3(maxs, bounds.maxs);
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                );
            }
            1
        }
        Err(err) => {
            unsafe { write_error(error, encode_handle_error(err)) };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`. Returned pointer stays valid until the
/// next `idt3_rs_cm_load` or `idt3_rs_cm_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_entity_string(world: *const World) -> *const u8 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_ENTITY_STRING);
    let world = unsafe { &*world };
    world
        .space
        .entity_bytes()
        .map_or(ptr::null(), |b| b.as_ptr())
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`. Returned pointer stays valid until the
/// next `idt3_rs_cm_load` or `idt3_rs_cm_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_cluster_pvs(world: *const World, cluster: i32) -> *const u8 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_CLUSTER_PVS);
    let world = unsafe { &*world };
    world
        .space
        .pvs_row(cluster)
        .map_or(ptr::null(), |b| b.as_ptr())
}

/// Whether `target` may be seen from `eye` (cgame's `trap_R_inPVS`): 1 or 0,
/// and -1 without a map.
///
/// # Safety
/// `world` came from `idt3_rs_cm_new`; `eye` and `target` are readable for 3 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_sees(
    world: *const World,
    eye: *const f32,
    target: *const f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_SEES);
    let world = unsafe { &*world };
    let (eye, target) = unsafe { (read_vec3(eye), read_vec3(target)) };
    world.space.sees(eye, target).map_or(-1, i32::from)
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `error` is writable if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_leaf_info(
    world: *const World,
    leaf: i32,
    want_area: i32,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_LEAF_INFO);
    let world = unsafe { &*world };
    let res = if want_area != 0 {
        world.space.area_of_leaf(leaf)
    } else {
        world.space.cluster_of_leaf(leaf)
    };
    match res {
        Ok(val) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                )
            };
            val
        }
        Err(_) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_BAD_INDEX,
                        ..CMError::default()
                    },
                )
            };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `point` is readable for 3 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_point_leaf(
    world: *const World,
    point: *const f32,
    effort: *mut CEffort,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_POINT_LEAF);
    let world = unsafe { &*world };
    let (leaf, eff) = world.space.point_leaf(unsafe { read_vec3(point) });
    unsafe { write_effort(effort, eff) };
    leaf as i32
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `mins`/`maxs` readable for 3 floats;
/// `list` writable for `list_size` `i32`s if `list_size > 0`; `last_leaf` writable if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_box_leafnums(
    world: *const World,
    mins: *const f32,
    maxs: *const f32,
    list: *mut i32,
    list_size: i32,
    last_leaf: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_BOX_LEAFNUMS);
    let world = unsafe { &*world };
    let bounds = Bounds {
        mins: unsafe { read_vec3(mins) },
        maxs: unsafe { read_vec3(maxs) },
    };
    let cap = list_size.max(0) as usize;
    // Fixed stack buffer for common sizes, Vec only if caller passes a huge array.
    let mut stack = [0usize; 256];
    let mut heap;
    let buf: &mut [usize] = if cap <= stack.len() {
        &mut stack[..cap]
    } else {
        heap = alloc::vec![0usize; cap];
        &mut heap
    };
    let touched = world.space.leaves_in_box(bounds, buf);
    if !list.is_null() {
        for (i, &leaf) in buf[..touched.count].iter().enumerate() {
            unsafe { list.add(i).write(leaf as i32) };
        }
    }
    if !last_leaf.is_null() {
        unsafe { last_leaf.write(touched.last_leaf as i32) };
    }
    touched.count as i32
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `point` readable for 3 floats; `origin`
/// readable for 3 floats if non-null; `axes` readable for 9 floats if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_point_contents(
    world: *const World,
    point: *const f32,
    handle: i32,
    origin: *const f32,
    axes: *const f32,
    effort: *mut CEffort,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_POINT_CONTENTS);
    let world = unsafe { &*world };
    let p = unsafe { read_vec3(point) };
    let res = if origin.is_null() && axes.is_null() {
        world.space.contents_at(p, handle)
    } else {
        let pose = Pose {
            origin: unsafe { read_vec3(origin) },
            axes: unsafe { read_axes(axes) },
        };
        world.space.contents_at_pose(p, handle, pose)
    };
    match res {
        Ok((contents, eff)) => {
            unsafe {
                write_effort(effort, eff);
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                );
            }
            contents
        }
        Err(err) => {
            unsafe { write_error(error, encode_handle_error(err)) };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `start`/`end` readable for 3 floats;
/// `mins`/`maxs`/`origin` readable for 3 floats if non-null; `axes` readable for 9 floats if non-null;
/// `rules` and `out_trace` are non-null valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_trace(
    world: *mut World,
    start: *const f32,
    end: *const f32,
    mins: *const f32,
    maxs: *const f32,
    handle: i32,
    mask: i32,
    capsule: i32,
    origin: *const f32,
    axes: *const f32,
    transformed: i32,
    rules: *const CMRules,
    out_trace: *mut CTrace,
    effort: *mut CEffort,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_TRACE);
    let world = unsafe { &mut *world };
    let sweep = Sweep {
        start: unsafe { read_vec3(start) },
        end: unsafe { read_vec3(end) },
        bounds: Bounds {
            mins: unsafe { read_vec3(mins) },
            maxs: unsafe { read_vec3(maxs) },
        },
        mask,
        capsule: capsule != 0,
    };
    let r = unsafe { *rules };
    let rules = Rules {
        no_curves: r.no_curves != 0,
        point_curve_clip: r.point_curve_clip != 0,
        record_debug: r.record_debug != 0,
    };

    let outcome = if transformed != 0 {
        let pose = Pose {
            origin: unsafe { read_vec3(origin) },
            axes: unsafe { read_axes(axes) },
        };
        world
            .space
            .sweep_transformed(handle, sweep, pose, rules, &mut world.scratch)
    } else {
        world.space.sweep(handle, sweep, rules, &mut world.scratch)
    };

    match outcome {
        Ok(out) => {
            world.space.record_outcome(&out);
            unsafe {
                out_trace.write(out.trace.into());
                write_effort(effort, out.effort);
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                );
            }
            1
        }
        Err(err) => {
            unsafe { write_error(error, encode_handle_error(err)) };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `error` is writable if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_adjust_area_portal(
    world: *mut World,
    area1: i32,
    area2: i32,
    open: i32,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_ADJUST_AREA_PORTAL);
    let world = unsafe { &mut *world };
    match world.space.set_area_portal(area1, area2, open != 0) {
        Ok(()) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                )
            };
            1
        }
        Err(err) => {
            unsafe { write_error(error, encode_area_error(err)) };
            0
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `error` is writable if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_areas_connected(
    world: *const World,
    area1: i32,
    area2: i32,
    no_areas: i32,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_AREAS_CONNECTED);
    let world = unsafe { &*world };
    match world.space.are_areas_joined(area1, area2, no_areas != 0) {
        Ok(connected) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                )
            };
            i32::from(connected)
        }
        Err(err) => {
            unsafe { write_error(error, encode_area_error(err)) };
            -1
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `buffer` is writable for `(numAreas + 7) >> 3` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_write_area_bits(
    world: *const World,
    buffer: *mut u8,
    area: i32,
    no_areas: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_WRITE_AREA_BITS);
    let world = unsafe { &*world };
    let bytes = world.space.area_bitset_bytes();
    if bytes > 0 && !buffer.is_null() {
        let out = unsafe { core::slice::from_raw_parts_mut(buffer, bytes) };
        if no_areas != 0 || area == -1 {
            out.fill(0xFF);
        } else if area >= 0 {
            for member in world.space.area_group_members(area as usize) {
                if let Some(byte) = out.get_mut(member >> 3) {
                    *byte |= 1 << (member & 7);
                }
            }
        }
    }
    bytes as i32
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `chopped_warnings` writable if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_debug_surface_build(
    world: *mut World,
    debug_size: f32,
    chopped_warnings: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_DEBUG_SURFACE_BUILD);
    let world = unsafe { &mut *world };
    world.debug_surface = world.space.debug_surface(debug_size);
    match world.debug_surface.as_ref() {
        None => -1,
        Some(surface) => {
            if !chopped_warnings.is_null() {
                unsafe { chopped_warnings.write(surface.chopped_warnings as i32) };
            }
            surface.polygons.len() as i32
        }
    }
}

/// # Safety
/// `world` came from `idt3_rs_cm_new`; `poly` writable. Returned `points`
/// pointer stays valid until the next `idt3_rs_cm_debug_surface_build`,
/// `idt3_rs_cm_load`, or `idt3_rs_cm_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cm_debug_surface_poly(
    world: *const World,
    index: i32,
    poly: *mut CDebugPoly,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CM_DEBUG_SURFACE_POLY);
    let world = unsafe { &*world };
    let Some(surface) = world.debug_surface.as_ref() else {
        return 0;
    };
    let Ok(idx) = usize::try_from(index) else {
        return 0;
    };
    let Some(item) = surface.polygons.get(idx) else {
        return 0;
    };
    let points_ptr = if item.points.is_empty() {
        ptr::null()
    } else {
        // Vec3 is #[repr(transparent)] over [f32; 3].
        item.points.as_ptr().cast::<f32>()
    };
    unsafe {
        poly.write(CDebugPoly {
            color: item.color,
            num_points: item.points.len() as i32,
            points: points_ptr,
        });
    }
    1
}
