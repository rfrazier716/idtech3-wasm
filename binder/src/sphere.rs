//! Whether two balls touch and the ball around two, called by `tr_extramath.c`
//! (`SpheresIntersect`, `BoundingSphereOfSpheres`).
use render::Ball;

/// 1 if the balls overlap or touch, else 0.
///
/// # Safety
/// Both places can be read (3 floats each).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_spheres_touch(
    at1: *const [f32; 3],
    radius1: f32,
    at2: *const [f32; 3],
    radius2: f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SPHERES_TOUCH);
    let (a, b) = unsafe { (*at1, *at2) };
    Ball {
        at: a,
        radius: radius1,
    }
    .touches(Ball {
        at: b,
        radius: radius2,
    }) as i32
}

/// Writes the place and reach of a ball holding both.
///
/// # Safety
/// Both places can be read; `at` has room for 3 floats and `radius` for 1.
/// `at` may be one of the inputs' places: all is read first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_spheres_around(
    at1: *const [f32; 3],
    radius1: f32,
    at2: *const [f32; 3],
    radius2: f32,
    at: *mut [f32; 3],
    radius: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SPHERES_AROUND);
    let (a, b) = unsafe { (*at1, *at2) };
    let ball = Ball {
        at: a,
        radius: radius1,
    }
    .around(Ball {
        at: b,
        radius: radius2,
    });
    unsafe {
        *at = ball.at;
        *radius = ball.radius;
    }
}
