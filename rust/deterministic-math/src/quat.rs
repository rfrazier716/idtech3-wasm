//! Unit quaternions for rotation, `[x, y, z, w]`.
//!
//! Every function is single IEEE 754 operations in the order its doc
//! gives, plus [`crate::sqrt`] or [`crate::sin_cos`] where named, so
//! bits are pinned on every target. None of them renormalizes unless
//! it says so: a game that composes many rotations renormalizes with
//! [`quat_normalize`] where it chooses to.

use crate::{Mat3, Vec3, add, cross, lerp, scale, sin_cos, sqrt};

/// A rotation quaternion `[x, y, z, w]`: vector part first, scalar
/// last (the glTF and IQM order, so baked data needs no shuffle).
pub type Quat = [f32; 4];

/// The identity rotation `[0, 0, 0, 1]`.
pub const QUAT_IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

/// The Hamilton product `a * b`: rotating by the result is rotating by
/// `b` first, then by `a`. Lanes, each summed left to right:
/// `x = aw*bx + ax*bw + ay*bz - az*by`,
/// `y = aw*by - ax*bz + ay*bw + az*bx`,
/// `z = aw*bz + ax*by - ay*bx + az*bw`,
/// `w = aw*bw - ax*bx - ay*by - az*bz`.
/// Exact for the identity on either side.
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// `[-x, -y, -z, w]`: the inverse of a unit quaternion. Exact.
pub fn quat_conjugate(q: Quat) -> Quat {
    [-q[0], -q[1], -q[2], q[3]]
}

/// `ax*bx + ay*by + az*bz + aw*bw`, summed left to right.
pub fn quat_dot(a: Quat, b: Quat) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// `q` scaled to unit length through [`crate::sqrt`] of
/// [`quat_dot`]`(q, q)`, one division per lane by that length. A zero
/// (or underflowing to zero) quaternion gives [`QUAT_IDENTITY`], so a
/// degenerate blend never yields NaN. Non-finite lanes propagate.
/// Result length within `3` ulp of 1 for finite non-zero input.
pub fn quat_normalize(q: Quat) -> Quat {
    let len = sqrt(quat_dot(q, q));
    if len == 0.0 {
        QUAT_IDENTITY
    } else {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    }
}

/// Normalized linear interpolation from `a` to `b` along the shorter
/// arc: when [`quat_dot`]`(a, b) < 0`, `b` is negated first (exact),
/// then each lane is [`crate::lerp`]`(a, b', t)` and the result goes
/// through [`quat_normalize`]. Not constant angular speed (that is
/// slerp, deliberately not offered: pose blending wants the cheaper,
/// commutative-enough nlerp, and one blend rule everywhere keeps
/// server and client agreeing). At `t == 0` returns `a` normalized;
/// at `t == 1` returns `b'` normalized only to rounding.
pub fn quat_nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let b = if quat_dot(a, b) < 0.0 {
        [-b[0], -b[1], -b[2], -b[3]]
    } else {
        b
    };
    quat_normalize([
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ])
}

/// `v` rotated by unit `q`, as `v + 2w (u x v) + 2 (u x (u x v))` with
/// `u` the vector part, through [`crate::cross`], [`crate::scale`] and
/// [`crate::add`] in that order. Within `4e-7 * |v|` of the exact
/// rotation for unit `q`.
pub fn quat_rotate(q: Quat, v: Vec3) -> Vec3 {
    let u = [q[0], q[1], q[2]];
    let c1 = cross(u, v);
    let c2 = cross(u, c1);
    add(add(v, scale(c1, 2.0 * q[3])), scale(c2, 2.0))
}

/// The rotation of `radians` about unit `axis`:
/// `[axis * s, c]` with `(s, c) = `[`crate::sin_cos`]`(radians * 0.5)`.
/// `axis` is not normalized here. Within the [`crate::sin`] bound for
/// `abs(radians) <= 2^17`; callers with large angles reduce first
/// ([`crate::periodic_phase`] for time-driven spins).
pub fn quat_from_axis_angle(axis: Vec3, radians: f32) -> Quat {
    let (s, c) = sin_cos(radians * 0.5);
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

/// Axis rows of unit `q` (the rotated basis vectors, the
/// `contracts::SceneEntity::axis` shape): `axis[i]` is
/// [`quat_rotate`]`(q, e_i)` written out as the standard
/// `1 - 2(yy + zz)`, `2(xy + wz)`, `2(xz - wy)` on the first row and
/// cyclically on the others, each product and sum in that order. Each lane within `4e-7` of the exact matrix for
/// unit `q`. Rows of a non-unit `q` are scaled and skewed; normalize
/// first.
pub fn quat_to_mat3(q: Quat) -> Mat3 {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}
