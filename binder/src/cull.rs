//! Whether a box or a ball is inside the view, called by `tr_main.c`.
//! Types mirror `tr_cull_rust.h`. The planes are the view's `cplane_t`.
use render::{Cull, Frustum, Plane, Pose, Vec3};

/// `cplane_t`
#[repr(C)]
pub struct Cplane {
    normal: Vec3,
    dist: f32,
    _kind: [u8; 4],
}

/// `idt3_pose_t`
#[repr(C)]
pub struct CPose {
    origin: Vec3,
    axis: [Vec3; 3],
}

const _: () = assert!(size_of::<Cplane>() == 20 && size_of::<CPose>() == 48);

fn answer(c: Cull) -> i32 {
    match c {
        Cull::In => 0,
        Cull::Clip => 1,
        Cull::Out => 2,
    }
}

/// Runs `f` on a view of at most 5 planes.
///
/// # Safety
/// `planes` has `count` readable planes.
unsafe fn with_view<R>(planes: *const Cplane, count: i32, no_cull: i32, f: impl FnOnce(&Frustum) -> R) -> R {
    let mut copy = [Plane { normal: [0.0; 3], dist: 0.0 }; 5];
    let n = (count.max(0) as usize).min(5);
    for (i, slot) in copy.iter_mut().enumerate().take(n) {
        let p = unsafe { &*planes.add(i) };
        *slot = Plane { normal: p.normal, dist: p.dist };
    }
    f(&Frustum { planes: &copy[..n], no_cull: no_cull != 0 })
}

/// A box in world space (`no_cull` does not apply).
///
/// # Safety
/// `planes` has `count` planes, `bounds` has 2 points; all readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cull_box(planes: *const Cplane, count: i32, bounds: *const [Vec3; 2]) -> i32 {
    answer(unsafe { with_view(planes, count, 0, |f| f.world_box(*bounds)) })
}

/// A box in the model's space.
///
/// # Safety
/// As `idt3_rs_cull_box`, and `pose` is readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cull_local_box(
    planes: *const Cplane,
    count: i32,
    no_cull: i32,
    pose: *const CPose,
    bounds: *const [Vec3; 2],
) -> i32 {
    let pose = unsafe { &*pose };
    let pose = Pose { origin: pose.origin, axis: pose.axis };
    answer(unsafe { with_view(planes, count, no_cull, |f| f.local_box(&pose, *bounds)) })
}

/// A ball in world space.
///
/// # Safety
/// As `idt3_rs_cull_box`, and `point` is readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cull_ball(
    planes: *const Cplane,
    count: i32,
    no_cull: i32,
    point: *const Vec3,
    radius: f32,
) -> i32 {
    answer(unsafe { with_view(planes, count, no_cull, |f| f.ball(*point, radius)) })
}

/// A ball around a point in the model's space.
///
/// # Safety
/// As `idt3_rs_cull_ball`, and `pose` is readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cull_local_ball(
    planes: *const Cplane,
    count: i32,
    no_cull: i32,
    pose: *const CPose,
    point: *const Vec3,
    radius: f32,
) -> i32 {
    let pose = unsafe { &*pose };
    let pose = Pose { origin: pose.origin, axis: pose.axis };
    answer(unsafe { with_view(planes, count, no_cull, |f| f.ball(pose.to_world(*point), radius)) })
}
