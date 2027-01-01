//! Deterministic scalar, three-vector and rotation primitives: the same
//! bits on every target, for code on both sides of a network that must agree.
//!
//! This is a foundation crate (rust/README.md, "Tiers"): it sits under
//! engine core and the SDK alike, depends on nothing, and holds no
//! state. It is not an engine capability and has no contract status;
//! it is arithmetic. Core, legacy, sdk, game and app crates may name
//! it; contracts may not, so no permanent surface depends on it.
//!
//! Why it exists: `core` has no float `sqrt`, `sin`, `cos` or `exp2`,
//! and platform libm results differ in the last bits between targets,
//! which would let a server and a client disagree about where a
//! platform is or how long a vector is. So each function here is
//! either correctly rounded (pinned by IEEE 754 itself) or a fixed
//! sequence of single IEEE 754 `+ - * /` operations in a fixed order
//! (pinned by the order: Rust never contracts into fused
//! multiply-add), which gives the same bits on wasm32 and on every
//! native target.
//!
//! | Function | Accuracy | Edge cases |
//! |---|---|---|
//! | [`sqrt`] | correctly rounded, bit-identical to IEEE `sqrtf` / wasm `f32.sqrt` | `±0` keep sign, `+inf` to `+inf`, negative, `-inf` and NaN to NaN, subnormals exact |
//! | [`sin`], [`cos`], [`sin_cos`] | absolute error at most `2e-7` for `abs(x) <= 2^16`; deterministic but no bound promised beyond | `sin(±0) = ±0`, `cos(±0) = 1`, NaN and infinities to NaN |
//! | [`exp2_nonpositive`] | relative error at most `2e-7` on `[-126, 0]`, exact at integers | `0` and positive to `1`, below `-126` (and `-inf`) to `+0`, never subnormal, NaN to NaN |
//! | [`lerp`], [`lerp_vec3`] | the one expression `a + f * (b - a)`, not correctly rounded | exactly `a` at `frac == 0` when `b - a` is finite, except an `a` of `-0.0` comes back `+0.0` when `b - a` is positive; `b` at `frac == 1` only to rounding |
//! | [`add`], [`sub`], [`scale`], [`ma`], [`dot`], [`cross`], [`reject`] | single operations in the documented order | IEEE 754 propagation |
//! | [`length`], [`normalize`] | through [`sqrt`] | zero vector normalizes to `([0.0; 3], 0.0)`; non-finite lanes propagate |
//! | [`angle_mod`], [`angle_mod_180`] | the stock 1/65536-turn quantization, expression pinned in `f64` as stock promotes it | NaN to `+0.0`; infinities saturate (C leaves both undefined) |
//! | [`angle_subtract`] | bit-identical to the stock wrap loops for `abs(a - b) <= 540`, exact remainder first beyond | non-finite to NaN |
//! | [`angle_to_short`], [`short_to_angle`], [`deg_to_rad`] | the one stock expression each | NaN short is 0 |
//! | [`angles_to_axis`] | stock forward/left/up rows from [`sin_cos`]; lanes within `1e-6` while radians stay in the trig bound | non-finite to NaN lanes |
//! | [`periodic_phase`] | exact integer reduction of `i64` milliseconds, then one `f64` scale to `[0, 2 pi]` | period 0 to `0.0` |
//! | [`quat_mul`], [`quat_conjugate`], [`quat_dot`], [`quat_rotate`], [`quat_to_mat3`] | single operations in the documented order; rotation lanes within `4e-7` for unit input | identity exact; non-unit input not corrected |
//! | [`quat_normalize`], [`quat_nlerp`] | through [`sqrt`]; nlerp takes the shorter arc | zero quaternion normalizes to [`QUAT_IDENTITY`] |
//! | [`quat_from_axis_angle`] | through [`sin_cos`] of the half angle | axis not normalized |
//! | [`mat3x4_from_axis_origin`], [`mat3x4_axis_origin`] | moves only, exact round trip | none |
//! | [`mat3x4_mul`], [`mat3x4_transform_point`], [`mat3x4_transform_vector`], [`mat3x4_from_rotation_translation_scale`] | single operations in the documented order | identity exact |
//! | [`mat3x4_inverse_similarity`] | within `1e-6` relative for similarity transforms, scale in `[1e-3, 1e3]` | not a general affine inverse; zero scale to non-finite |
//!
//! NaN: only the explicit early returns give the canonical `f32::NAN`:
//! [`sqrt`] of a negative or NaN argument, [`sin_cos`] (and so [`sin`]
//! and [`cos`]) of a non-finite argument, [`exp2_nonpositive`] of NaN,
//! and [`angle_subtract`] of a non-finite difference. Every other NaN is NaN with its bits not promised, whether it
//! propagates from a NaN argument (a NaN lane through [`dot`]) or
//! arithmetic produces it from non-NaN arguments ([`normalize`] of
//! `[inf, 0, 0]` computes `inf * 0`; an overflowed [`lerp`] difference
//! computes `0 * inf`): x86 and wasm give different payload and sign
//! bits there. Compare NaN results with `is_nan`, never by bits.
//!
//! Not here, deliberately: fast or approximate inverse square roots.
//! The engine keeps its legacy approximations (collision's
//! capsule-solver `approx_root`, render's `Q_rsqrt` and
//! `roughly_unit`) where their error is observable, and moves to this
//! crate only in a slice that proves the change, never silently.
//!
//! Rotation math is here, not in its consumers (decided with anim,
//! #208, the first consumer): angle wrap and quantization, the stock
//! angles-to-axis convention, unit quaternions, axis rows and 3x4
//! affine transforms, and integer-time phase reduction. Anim,
//! world-entities, render and client all need the same few, and a
//! private copy per crate would repeat the Tier A duplication this
//! crate was made to end. Shapes are free functions over plain arrays,
//! like [`Vec3`]: [`Quat`] is `[x, y, z, w]`, [`Mat3`] is three axis
//! rows (the `contracts::SceneEntity::axis` shape), [`Mat3x4`] is a
//! row-major 3x4 affine matrix (the skinning palette shape).
//! Animation-specific math (joint transforms, pose blending, additive
//! layers, hit-box derivation) stays in anim. Push-cube keeps its own
//! frozen `angles_to_axis` and angle shorts (it is the zero-SDK
//! contract proof and is not migrated).
#![no_std]
#![forbid(unsafe_code)]

mod angle;
mod exp2;
mod lerp;
mod mat;
mod phase;
mod quat;
mod sqrt;
mod trig;
mod vec3;

pub use angle::{
    angle_mod, angle_mod_180, angle_subtract, angle_to_short, angles_to_axis, deg_to_rad,
    short_to_angle,
};
pub use exp2::exp2_nonpositive;
pub use lerp::{lerp, lerp_vec3};
pub use mat::{
    MAT3_IDENTITY, MAT3X4_IDENTITY, Mat3, Mat3x4, mat3x4_axis_origin, mat3x4_from_axis_origin,
    mat3x4_from_rotation_translation_scale, mat3x4_inverse_similarity, mat3x4_mul,
    mat3x4_transform_point, mat3x4_transform_vector,
};
pub use phase::periodic_phase;
pub use quat::{
    QUAT_IDENTITY, Quat, quat_conjugate, quat_dot, quat_from_axis_angle, quat_mul, quat_nlerp,
    quat_normalize, quat_rotate, quat_to_mat3,
};
pub use sqrt::sqrt;
pub use trig::{cos, sin, sin_cos};
pub use vec3::{add, cross, dot, length, ma, normalize, reject, scale, sub};

/// A point or direction: `[x, y, z]`. The same type as
/// `contracts::Vec3`, named here so this crate needs no contracts edge.
pub type Vec3 = [f32; 3];
