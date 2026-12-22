//! Whether a box or a ball is inside the view, called by `tr_main.c`.
//! Types mirror `tr_cull_rust.h`. The planes are the view's `cplane_t`.
use render::{Cull, Frame, Frustum, Plane, Pose, SidePlane, Stage, Vec3, side_of_box};

/// `cplane_t`
#[repr(C)]
pub struct Cplane {
    normal: Vec3,
    dist: f32,
    kind: u8,
    sign_bits: u8,
    _pad: [u8; 2],
}

/// `idt3_pose_t`
#[repr(C)]
pub struct CPose {
    origin: Vec3,
    axis: [Vec3; 3],
}

/// `mdvFrame_t`
#[repr(C)]
pub struct CFrame {
    bounds: [Vec3; 2],
    center: Vec3,
    radius: f32,
}

const _: () =
    assert!(size_of::<Cplane>() == 20 && size_of::<CPose>() == 48 && size_of::<CFrame>() == 40);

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
unsafe fn with_view<R>(
    planes: *const Cplane,
    count: i32,
    no_cull: i32,
    f: impl FnOnce(&Frustum) -> R,
) -> R {
    let mut copy = [Plane {
        normal: [0.0; 3],
        dist: 0.0,
    }; 5];
    let n = (count.max(0) as usize).min(5);
    for (i, slot) in copy.iter_mut().enumerate().take(n) {
        let p = unsafe { &*planes.add(i) };
        *slot = Plane {
            normal: p.normal,
            dist: p.dist,
        };
    }
    f(&Frustum {
        planes: &copy[..n],
        no_cull: no_cull != 0,
    })
}

/// A box in world space (`no_cull` does not apply).
///
/// # Safety
/// `planes` has `count` planes, `bounds` has 2 points; all readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cull_box(
    planes: *const Cplane,
    count: i32,
    bounds: *const [Vec3; 2],
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CULL_BOX);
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CULL_LOCAL_BOX);
    let pose = unsafe { &*pose };
    let pose = Pose {
        origin: pose.origin,
        axis: pose.axis,
    };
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CULL_BALL);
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CULL_LOCAL_BALL);
    let pose = unsafe { &*pose };
    let pose = Pose {
        origin: pose.origin,
        axis: pose.axis,
    };
    answer(unsafe {
        with_view(planes, count, no_cull, |f| {
            f.ball(pose.to_world(*point), radius)
        })
    })
}

/// A model between two frames. The answer is the cull in bits 0-1 and the
/// deciding test in bits 2-3 (0 ball, 1 ball clipped then box, 2 box).
///
/// # Safety
/// As `idt3_rs_cull_local_ball`, and `new` and `old` are readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_cull_model(
    planes: *const Cplane,
    count: i32,
    no_cull: i32,
    pose: *const CPose,
    new: *const CFrame,
    old: *const CFrame,
    same: i32,
    scaled: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CULL_MODEL);
    let pose = unsafe { &*pose };
    let pose = Pose {
        origin: pose.origin,
        axis: pose.axis,
    };
    let frame = |f: *const CFrame| {
        let f = unsafe { &*f };
        Frame {
            bounds: f.bounds,
            center: f.center,
            radius: f.radius,
        }
    };
    let (new, old) = (frame(new), frame(old));
    let (cull, stage) = unsafe {
        with_view(planes, count, no_cull, |f| {
            f.model_staged(&pose, &new, &old, same != 0, scaled != 0)
        })
    };
    answer(cull)
        | match stage {
            Stage::Ball => 0,
            Stage::ClippedBall => 4,
            Stage::Box => 8,
        }
}

/// Which side of a plane a box is on: 1 in front, 2 behind, 3 both
/// (`BoxOnPlaneSide` in `q_math.c`).
///
/// # Safety
/// `mins`, `maxs` and `plane` are readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_box_on_plane_side(
    mins: *const Vec3,
    maxs: *const Vec3,
    plane: *const Cplane,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BOX_ON_PLANE_SIDE);
    let p = unsafe { &*plane };
    let p = SidePlane {
        normal: p.normal,
        dist: p.dist,
        kind: p.kind,
        sign_bits: p.sign_bits,
    };
    i32::from(side_of_box(&p, unsafe { *mins }, unsafe { *maxs }))
}
