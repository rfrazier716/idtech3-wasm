//! Rotation axes and 3x4 affine transforms.
//!
//! Two shapes, one convention each:
//!
//! - [`Mat3`] is three axis rows, `[forward, left, up]` for an entity
//!   (the stock and `contracts::SceneEntity::axis` shape): row `i` is
//!   where basis vector `e_i` goes. A point `p` in that frame is at
//!   `p[0]*axis[0] + p[1]*axis[1] + p[2]*axis[2]`.
//! - [`Mat3x4`] is a row-major 3x4 affine matrix `m`, the GPU skinning
//!   palette and IQM layout: `m[r] = [m_r0, m_r1, m_r2, t_r]` and
//!   `p' = M p + t`. Its 3x3 part is the *transpose* of the axis-row
//!   form: `m[r][c] == axis[c][r]`. [`mat3x4_from_axis_origin`] and
//!   [`mat3x4_axis_origin`] convert exactly (moves only, no
//!   arithmetic).
//!
//! Every function is single IEEE 754 operations in the order its doc
//! gives.

use crate::{Quat, Vec3, quat_to_mat3};

/// Three axis rows: row `i` is the image of basis vector `e_i`.
pub type Mat3 = [Vec3; 3];

/// Row-major 3x4 affine matrix: `[[m00, m01, m02, tx], [m10, m11, m12, ty], [m20, m21, m22, tz]]`.
pub type Mat3x4 = [[f32; 4]; 3];

/// The identity axis rows.
pub const MAT3_IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The identity transform.
pub const MAT3X4_IDENTITY: Mat3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// Axis rows and an origin as one affine transform. Exact (moves only).
pub fn mat3x4_from_axis_origin(axis: Mat3, origin: Vec3) -> Mat3x4 {
    [
        [axis[0][0], axis[1][0], axis[2][0], origin[0]],
        [axis[0][1], axis[1][1], axis[2][1], origin[1]],
        [axis[0][2], axis[1][2], axis[2][2], origin[2]],
    ]
}

/// The inverse split of [`mat3x4_from_axis_origin`]: axis rows and the
/// translation. Exact (moves only); round-trips bit for bit.
pub fn mat3x4_axis_origin(m: Mat3x4) -> (Mat3, Vec3) {
    (
        [
            [m[0][0], m[1][0], m[2][0]],
            [m[0][1], m[1][1], m[2][1]],
            [m[0][2], m[1][2], m[2][2]],
        ],
        [m[0][3], m[1][3], m[2][3]],
    )
}

/// The similarity transform that scales uniformly by `scale`, rotates
/// by unit `q`, then translates by `t`: 3x3 part
/// `scale * `[`crate::quat_to_mat3`]`(q)` transposed into row-major
/// form (each lane one multiply by `scale`), translation `t`.
pub fn mat3x4_from_rotation_translation_scale(q: Quat, t: Vec3, scale: f32) -> Mat3x4 {
    let axis = quat_to_mat3(q);
    [
        [
            scale * axis[0][0],
            scale * axis[1][0],
            scale * axis[2][0],
            t[0],
        ],
        [
            scale * axis[0][1],
            scale * axis[1][1],
            scale * axis[2][1],
            t[1],
        ],
        [
            scale * axis[0][2],
            scale * axis[1][2],
            scale * axis[2][2],
            t[2],
        ],
    ]
}

/// The composition `a * b`: applying the result is applying `b`, then
/// `a`. Each 3x3 lane is the row-column dot summed left to right;
/// each translation lane is that dot plus `a`'s translation, added
/// last. Exact when either side is [`MAT3X4_IDENTITY`] and the other is
/// finite.
pub fn mat3x4_mul(a: Mat3x4, b: Mat3x4) -> Mat3x4 {
    let mut out = [[0.0; 4]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
        out[r][3] = a[r][0] * b[0][3] + a[r][1] * b[1][3] + a[r][2] * b[2][3] + a[r][3];
    }
    out
}

/// `M p + t`, each lane the row dot summed left to right, then `+ t`.
pub fn mat3x4_transform_point(m: Mat3x4, p: Vec3) -> Vec3 {
    [
        m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3],
        m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3],
        m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3],
    ]
}

/// `M v` (no translation), each lane the row dot summed left to right.
pub fn mat3x4_transform_vector(m: Mat3x4, v: Vec3) -> Vec3 {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// The inverse of a similarity transform (rotation times a uniform
/// non-zero scale, plus translation): the 3x3 part is the transpose
/// divided by the squared scale, where the squared scale is the mean
/// of the three rows' squared lengths, computed in `f64` (the rows of
/// a rounded rotation matrix have norms differing from the scale by
/// about `1e-6` relative each; averaging keeps the inverse inside its
/// bound, where the first row alone measured `2.2e-6`); the
/// translation is `-(M^-1 t)`. Within `1e-6` relative of the exact
/// inverse for similarity transforms with scale in `[1e-3, 1e3]`.
/// Not a general affine inverse: shear or non-uniform scale gives a
/// wrong answer silently, and callers only pass similarity transforms
/// (anim's validated bind poses, entity placements). A zero scale
/// gives non-finite lanes.
pub fn mat3x4_inverse_similarity(m: Mat3x4) -> Mat3x4 {
    let row_len2 = |r: usize| {
        let (a, b, c) = (m[r][0] as f64, m[r][1] as f64, m[r][2] as f64);
        a * a + b * b + c * c
    };
    let s2 = (row_len2(0) + row_len2(1) + row_len2(2)) / 3.0;
    let mut out = [[0.0; 4]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = (m[c][r] as f64 / s2) as f32;
        }
    }
    let t = mat3x4_transform_vector(out, [m[0][3], m[1][3], m[2][3]]);
    out[0][3] = -t[0];
    out[1][3] = -t[1];
    out[2][3] = -t[2];
    out
}
