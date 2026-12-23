//! Entity clipping, called by `engine/code/server/sv_world.c` (`SV_Trace`,
//! `SV_ClipToEntity`, `SV_PointContents`). Rust sweeps through the world
//! and the entities the sector index files near the move; C raises any
//! `Com_Error` and prints `SV_AreaEntities: MAXCOUNT` after it returns.
//! Entities are read from the game's shared entity array where
//! `SV_LocateGameData` put it; `sv_world.c` gives the field offsets (that
//! layout is QVM ABI).
use collision::{Bounds, Rules, Sweep, Trace, Vec3};
use server::{ClipError, Scene, Shape, Solid, Tally};

use crate::collision::{
    CEffort, CMError, CMRules, CTrace, ERR_BAD_INDEX, ERR_OK, World, encode_handle_error,
    read_vec3, write_effort, write_error,
};
use crate::sectors::Index;

const SVF_CAPSULE: i32 = 0x0400;

/// `idt3_sv_gentities_t`: where the game keeps its entities and where in
/// each one the fields a probe reads are.
#[repr(C)]
pub struct Gentities {
    base: *const u8,
    stride: i32,
    number: i32,
    modelindex: i32,
    bmodel: i32,
    sv_flags: i32,
    contents: i32,
    owner: i32,
    mins: i32,
    maxs: i32,
    absmin: i32,
    origin: i32,
    angles: i32,
}

impl Gentities {
    /// # Safety
    /// Entity `n` lies in readable memory at `base + n * stride`.
    unsafe fn at(&self, n: i32, field: i32) -> *const u8 {
        unsafe {
            self.base
                .wrapping_offset(n as isize * self.stride as isize)
                .offset(field as isize)
        }
    }

    unsafe fn int(&self, n: i32, field: i32) -> i32 {
        unsafe { self.at(n, field).cast::<i32>().read_unaligned() }
    }

    unsafe fn vec(&self, n: i32, field: i32) -> [f32; 3] {
        let p = unsafe { self.at(n, field).cast::<f32>() };
        core::array::from_fn(|i| unsafe { p.add(i).read_unaligned() })
    }

    unsafe fn solid(&self, n: i32) -> Solid {
        unsafe {
            let bounds = Bounds {
                mins: Vec3(self.vec(n, self.mins)),
                maxs: Vec3(self.vec(n, self.maxs)),
            };
            Solid {
                number: self.int(n, self.number),
                owner: self.int(n, self.owner),
                contents: self.int(n, self.contents),
                shape: if self.int(n, self.bmodel) != 0 {
                    Shape::Model(self.int(n, self.modelindex))
                } else if self.int(n, self.sv_flags) & SVF_CAPSULE != 0 {
                    Shape::Capsule(bounds)
                } else {
                    Shape::Box(bounds)
                },
                origin: self.vec(n, self.origin),
                angles: self.vec(n, self.angles),
            }
        }
    }

    unsafe fn reach(&self, n: u16) -> server::Bounds {
        let n = i32::from(n);
        unsafe {
            server::Bounds {
                mins: self.vec(n, self.absmin),
                maxs: self.vec(n, self.absmin + 12),
            }
        }
    }
}

unsafe extern "C" {
    // The platform's (musl in the product), as AngleVectors' were.
    safe fn sin(x: f64) -> f64;
    safe fn cos(x: f64) -> f64;
}

fn trig(a: f64) -> (f64, f64) {
    (sin(a), cos(a))
}

fn encode(err: ClipError) -> CMError {
    match err {
        ClipError::BadModel => CMError {
            code: ERR_BAD_INDEX,
            ..CMError::default()
        },
        ClipError::Handle(e) => encode_handle_error(e),
    }
}

/// Runs `probe` on a scene over `world` and the entities in `ents`; writes
/// the effort, error and overflow count. `None` when the probe failed.
///
/// # Safety
/// As for the seams below.
unsafe fn with_scene<R>(
    world: *mut World,
    ents: *const Gentities,
    rules: *const CMRules,
    effort: *mut CEffort,
    error: *mut CMError,
    overflows: *mut i32,
    probe: impl FnOnce(&mut Scene) -> Result<R, ClipError>,
) -> Option<R> {
    let world = unsafe { &mut *world };
    let ents = unsafe { &*ents };
    let solid = |n: i32| unsafe { ents.solid(n) };
    let reach = |n: u16| unsafe { ents.reach(n) };
    let mut scene = Scene {
        space: &mut world.space,
        scratch: &mut world.scratch,
        rules: if rules.is_null() {
            Rules::default()
        } else {
            Rules::from(unsafe { *rules })
        },
        solid: &solid,
        reach: &reach,
        trig: &trig,
        tally: Tally::default(),
    };
    let result = probe(&mut scene);
    let tally = scene.tally;
    unsafe {
        write_effort(effort, tally.effort);
        if !overflows.is_null() {
            *overflows = tally.overflows as i32;
        }
    }
    match result {
        Ok(r) => {
            unsafe {
                write_error(
                    error,
                    CMError {
                        code: ERR_OK,
                        ..CMError::default()
                    },
                )
            };
            Some(r)
        }
        Err(e) => {
            unsafe { write_error(error, encode(e)) };
            None
        }
    }
}

/// # Safety
/// `start`/`end`/`mins`/`maxs` are readable for 3 floats each.
unsafe fn read_sweep(
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    mask: i32,
    capsule: i32,
) -> Sweep {
    unsafe {
        Sweep {
            start: read_vec3(start),
            end: read_vec3(end),
            bounds: Bounds {
                mins: read_vec3(mins),
                maxs: read_vec3(maxs),
            },
            mask,
            capsule: capsule != 0,
        }
    }
}

/// Moves a `mins`/`maxs` box from `start` to `end` through the world and
/// the linked entities, skipping `pass` and what it or its owner owns;
/// writes the trace to `out`. Returns 1, or 0 with `error` set.
///
/// # Safety
/// `world` came from `idt3_rs_cm_new`, `index` from
/// `idt3_rs_sv_sectors_clear`; `ents` describes the game's entity array,
/// in which every filed entity and `pass` (unless `ENTITYNUM_NONE`) are
/// readable; `start`/`mins`/`maxs`/`end` are readable for 3 floats; `out`,
/// `effort`, `error` and `overflows` are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_trace(
    world: *mut World,
    index: *mut Index,
    ents: *const Gentities,
    rules: *const CMRules,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    pass: i32,
    mask: i32,
    capsule: i32,
    out: *mut CTrace,
    effort: *mut CEffort,
    error: *mut CMError,
    overflows: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_TRACE);
    let sweep = unsafe { read_sweep(start, mins, maxs, end, mask, capsule) };
    let Some(index) = (unsafe { index.as_mut() }) else {
        return 0;
    };
    let traced = unsafe {
        with_scene(world, ents, rules, effort, error, overflows, |scene| {
            scene.trace(&index.sectors, &mut index.found, sweep, pass)
        })
    };
    finish(traced, out)
}

/// Moves a box from `start` to `end` against entity `entity` alone; writes
/// the trace to `out`. Returns 1, or 0 with `error` set.
///
/// # Safety
/// As `idt3_rs_sv_trace`, with entity `entity` readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_contact(
    world: *mut World,
    ents: *const Gentities,
    rules: *const CMRules,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    entity: i32,
    mask: i32,
    capsule: i32,
    out: *mut CTrace,
    effort: *mut CEffort,
    error: *mut CMError,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CONTACT);
    let sweep = unsafe { read_sweep(start, mins, maxs, end, mask, capsule) };
    let traced = unsafe {
        with_scene(
            world,
            ents,
            rules,
            effort,
            error,
            core::ptr::null_mut(),
            |scene| scene.contact(sweep, entity),
        )
    };
    finish(traced, out)
}

fn finish(traced: Option<Trace>, out: *mut CTrace) -> i32 {
    match traced {
        Some(trace) => {
            unsafe { out.write(trace.into()) };
            1
        }
        None => 0,
    }
}

/// The contents at `point` of the world and every linked entity there but
/// `pass`. `error` reports a failure (the result is then 0).
///
/// # Safety
/// As `idt3_rs_sv_trace`; `point` is readable for 3 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_contents(
    world: *mut World,
    index: *mut Index,
    ents: *const Gentities,
    point: *const f32,
    pass: i32,
    effort: *mut CEffort,
    error: *mut CMError,
    overflows: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CONTENTS);
    let point = unsafe { read_vec3(point) };
    let Some(index) = (unsafe { index.as_mut() }) else {
        return 0;
    };
    unsafe {
        with_scene(
            world,
            ents,
            core::ptr::null(),
            effort,
            error,
            overflows,
            |scene| scene.contents(&index.sectors, &mut index.found, point, pass),
        )
    }
    .unwrap_or(0)
}
