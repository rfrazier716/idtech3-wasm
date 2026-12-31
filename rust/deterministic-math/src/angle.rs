//! Angles in degrees: the stock wrap and quantization rules, and the
//! stock angles-to-axis convention.
//!
//! Every engine and game side that turns, aims or orients something
//! needs these, so they live here once (anim's swing damping,
//! world-entities' rotating movers, render and client orientation)
//! rather than in each consumer.

use crate::{Mat3, Vec3};

/// Degrees to radians as the one f32 expression
/// `deg * (core::f32::consts::TAU / 360.0)` (the constant folds to a
/// single f32). Every function here that converts uses exactly this.
pub fn deg_to_rad(deg: f32) -> f32 {
    deg * (core::f32::consts::TAU / 360.0)
}

/// The stock angle quantization: `deg` to the nearest-toward-zero
/// 1/65536 turn, wrapped into `[0, 360)`.
///
/// Expression (pinned, the stock C promotion to double kept):
/// `(360.0f64 / 65536.0) * (((deg as f64 * (65536.0f64 / 360.0)) as i32 & 65535) as f64)`,
/// then one cast to `f32`. The `as i32` truncates toward zero and
/// saturates out of range (Rust semantics; C's is undefined there).
/// The result is always one of the 65536 short-circle values, so
/// repeated application is idempotent.
///
/// Edge cases: NaN gives `+0.0` (`as i32` maps NaN to 0); `±inf`
/// saturate and give the saturated short's angle. Both differ from C,
/// where they are undefined behavior; callers that can hold non-finite
/// angles check first.
pub fn angle_mod(deg: f32) -> f32 {
    ((360.0f64 / 65536.0) * (((deg as f64 * (65536.0f64 / 360.0)) as i32 & 65535) as f64)) as f32
}

/// [`angle_mod`] folded into `(-180, 180]`: values above `180` have
/// `360` subtracted (one f32 subtraction). Same quantization and edge
/// cases as [`angle_mod`].
pub fn angle_mod_180(deg: f32) -> f32 {
    let m = angle_mod(deg);
    if m > 180.0 { m - 360.0 } else { m }
}

/// The signed difference `a - b` wrapped into `[-180, 180]`, unquantized.
///
/// For `abs(a - b) <= 540` this is bit-identical to the stock loops
/// (`d = a - b`, then subtract 360 while `d > 180`, add 360 while
/// `d < -180`, all f32). Beyond that, `d` is first reduced with the
/// exact f32 remainder by 360 and the loops then run at most once; the
/// bits there can differ from the stock repeated subtraction (stock
/// would loop for a very long time on such inputs). Non-finite `a - b`
/// gives `f32::NAN` (stock never terminates on infinities).
pub fn angle_subtract(a: f32, b: f32) -> f32 {
    let mut d = a - b;
    if !d.is_finite() {
        return f32::NAN;
    }
    if d.abs() > 540.0 {
        d %= 360.0;
    }
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    d
}

/// Degrees to the stock 16-bit angle short:
/// `((deg * 65536.0 / 360.0) as i32) & 65535`, f32 arithmetic in that
/// order. NaN gives 0.
pub fn angle_to_short(deg: f32) -> i32 {
    ((deg * 65536.0 / 360.0) as i32) & 65535
}

/// The stock 16-bit angle short to degrees: `short as f32 * (360.0 / 65536.0)`.
/// Any `i32` is accepted; values outside the short range scale the same way.
pub fn short_to_angle(short: i32) -> f32 {
    short as f32 * (360.0 / 65536.0)
}

/// Orientation axis rows for `[pitch, yaw, roll]` in degrees, the
/// stock convention: `axis[0]` forward, `axis[1]` left (negated right),
/// `axis[2]` up, so `angles_to_axis([0, 90, 0])` points forward along
/// `+y`. Rows are the rotated basis vectors, the shape of
/// `contracts::SceneEntity::axis`.
///
/// Each angle goes through [`deg_to_rad`] and one [`crate::sin_cos`];
/// rows are formed with the stock products in the stock order:
/// `forward = [cp*cy, cp*sy, -sp]`,
/// `right = [-sr*sp*cy + -cr*-sy, -sr*sp*sy + -cr*cy, -sr*cp]`,
/// `up = [cr*sp*cy + -sr*-sy, cr*sp*sy + -sr*cy, cr*cp]`,
/// `axis[1] = 0.0 - right` per lane.
///
/// Accuracy: each lane within `1e-6` of the exact rotation (the scaffold promised `4e-7`; the fill sweep measured `5.3e-7`, since a lane sums two triple products of trig values each bounded by `2e-7`) for angles
/// whose radians stay within the [`crate::sin`] bound (`abs(deg)` below
/// about 3.7 million). Callers with unbounded angles apply
/// [`angle_mod`] first. Non-finite angles give NaN lanes.
pub fn angles_to_axis(angles: Vec3) -> Mat3 {
    let (sp, cp) = crate::sin_cos(deg_to_rad(angles[0]));
    let (sy, cy) = crate::sin_cos(deg_to_rad(angles[1]));
    let (sr, cr) = crate::sin_cos(deg_to_rad(angles[2]));
    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    ];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    [
        forward,
        [0.0 - right[0], 0.0 - right[1], 0.0 - right[2]],
        up,
    ]
}
