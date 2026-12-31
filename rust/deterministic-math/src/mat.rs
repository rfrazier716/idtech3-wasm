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

use crate::{Quat, Vec3};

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
    let _ = (axis, origin);
    todo!("fill: m[r][c] = axis[c][r], m[r][3] = origin[r]")
}

/// The inverse split of [`mat3x4_from_axis_origin`]: axis rows and the
/// translation. Exact (moves only); round-trips bit for bit.
pub fn mat3x4_axis_origin(m: Mat3x4) -> (Mat3, Vec3) {
    let _ = m;
    todo!("fill: axis[c][r] = m[r][c], origin[r] = m[r][3]")
}

/// The similarity transform that scales uniformly by `scale`, rotates
/// by unit `q`, then translates by `t`: 3x3 part
/// `scale * `[`crate::quat_to_mat3`]`(q)` transposed into row-major
/// form (each lane one multiply by `scale`), translation `t`.
pub fn mat3x4_from_rotation_translation_scale(q: Quat, t: Vec3, scale: f32) -> Mat3x4 {
    let _ = (q, t, scale);
    todo!("fill: quat_to_mat3, transpose, scale lanes, set translation")
}

/// The composition `a * b`: applying the result is applying `b`, then
/// `a`. Each 3x3 lane is the row-column dot summed left to right;
/// each translation lane is that dot plus `a`'s translation, added
/// last. Exact when either side is [`MAT3X4_IDENTITY`] and the other is
/// finite.
pub fn mat3x4_mul(a: Mat3x4, b: Mat3x4) -> Mat3x4 {
    let _ = (a, b);
    todo!("fill: 3x4 affine product, sums left to right, translation added last")
}

/// `M p + t`, each lane the row dot summed left to right, then `+ t`.
pub fn mat3x4_transform_point(m: Mat3x4, p: Vec3) -> Vec3 {
    let _ = (m, p);
    todo!("fill: row dots left to right, plus translation")
}

/// `M v` (no translation), each lane the row dot summed left to right.
pub fn mat3x4_transform_vector(m: Mat3x4, v: Vec3) -> Vec3 {
    let _ = (m, v);
    todo!("fill: row dots left to right")
}

/// The inverse of a similarity transform (rotation times a uniform
/// non-zero scale, plus translation): the 3x3 part is the transpose
/// divided by the squared scale, where the squared scale is the
/// [`crate::dot`] of the first row with itself; the translation is
/// `-(M^-1 t)`. Within `1e-6` relative of the exact inverse for
/// similarity transforms with scale in `[1e-3, 1e3]`. Not a general
/// affine inverse: shear or non-uniform scale gives a wrong answer
/// silently, and callers only pass similarity transforms (anim's
/// validated bind poses, entity placements). A zero scale gives
/// non-finite lanes.
pub fn mat3x4_inverse_similarity(m: Mat3x4) -> Mat3x4 {
    let _ = m;
    todo!("fill: transpose / squared scale, then -(R^-1 t)")
}
