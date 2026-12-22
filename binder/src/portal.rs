//! Portal and mirror views, called by `engine/code/renderergl2/tr_main.c`
//! (R_GetPortalOrientations).
use render::{Beacon, Flat, Stance, carried, look_through};

use crate::sprite::{cos, sin};

/// A portal entity as C gathers it: 3 + 3 + 9 floats, then three ints.
#[repr(C)]
pub struct IdtBeacon {
    origin: [f32; 3],
    far_origin: [f32; 3],
    axes: [f32; 9],
    spins: i32,
    speed: i32,
    turn: i32,
}

/// The answer: the surface's origin and axes (12 floats), the camera's (12),
/// and where visibility is taken from.
#[repr(C)]
pub struct IdtThrough {
    surface: [f32; 12],
    camera: [f32; 12],
    sees_from: [f32; 3],
}

unsafe fn flat(p: *const f32) -> Flat {
    let v = unsafe { *p.cast::<[f32; 4]>() };
    Flat {
        normal: [v[0], v[1], v[2]],
        dist: v[3],
    }
}

/// Works out the view through a portal surface. `first` and `moved` are
/// planes as 4 floats (normal, dist). Returns 0 when no portal entity is near
/// (only `out.surface` axes written), 1 for a portal, 2 for a mirror;
/// `out.sees_from` is written whenever an entity was found.
///
/// # Safety
/// `first` and `moved` have 4 readable floats, `beacons` `count` entries,
/// `out` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_portal_view(
    first: *const f32,
    moved: *const f32,
    beacons: *const IdtBeacon,
    count: i32,
    time: i32,
    out: *mut IdtThrough,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PORTAL_VIEW);
    let list = if count > 0 {
        unsafe { core::slice::from_raw_parts(beacons, count as usize) }
    } else {
        &[]
    };
    let beacons = list.iter().map(|b| Beacon {
        origin: b.origin,
        far_origin: b.far_origin,
        axes: [
            [b.axes[0], b.axes[1], b.axes[2]],
            [b.axes[3], b.axes[4], b.axes[5]],
            [b.axes[6], b.axes[7], b.axes[8]],
        ],
        spins: b.spins,
        speed: b.speed,
        turn: b.turn,
    });
    let trig = |a: f64| (sin(a), cos(a));
    let v = look_through(
        unsafe { flat(first) },
        unsafe { flat(moved) },
        beacons,
        time,
        &trig,
    );
    let out = unsafe { &mut *out };
    let pack = |s: &render::Stance| -> [f32; 12] {
        let a = s.axes;
        [
            s.origin[0],
            s.origin[1],
            s.origin[2],
            a[0][0],
            a[0][1],
            a[0][2],
            a[1][0],
            a[1][1],
            a[1][2],
            a[2][0],
            a[2][1],
            a[2][2],
        ]
    };
    out.surface = pack(&v.surface);
    out.camera = pack(&v.camera);
    if let Some(p) = v.sees_from {
        out.sees_from = p;
    }
    match (v.found, v.mirror) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    }
}

unsafe fn stance(p: *const f32) -> Stance {
    let v = unsafe { *p.cast::<[f32; 12]>() };
    Stance {
        origin: [v[0], v[1], v[2]],
        axes: [[v[3], v[4], v[5]], [v[6], v[7], v[8]], [v[9], v[10], v[11]]],
    }
}

/// The viewer's stance on the far side of a portal or mirror. `eye`,
/// `surface` and `camera` are stances as 12 floats (origin, then three
/// axes). Writes `origin` (3), `axes` (9) and `plane` (normal, dist: 4).
///
/// # Safety
/// The stances have 12 readable floats each; `origin` 3, `axes` 9 and `plane`
/// 4 writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_portal_carry(
    eye: *const f32,
    surface: *const f32,
    camera: *const f32,
    origin: *mut f32,
    axes: *mut f32,
    plane: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PORTAL_CARRY);
    let (out, flat) = carried(unsafe { stance(eye) }, unsafe { stance(surface) }, unsafe {
        stance(camera)
    });
    unsafe {
        *origin.cast::<[f32; 3]>() = out.origin;
        *axes.cast::<[[f32; 3]; 3]>() = out.axes;
        *plane.cast::<[f32; 4]>() = [flat.normal[0], flat.normal[1], flat.normal[2], flat.dist];
    }
}
