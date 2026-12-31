//! Deterministic scalar and three-vector primitives: the same bits on
//! every target, for code on both sides of a network that must agree.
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
//!
//! NaN: only the explicit early returns give the canonical `f32::NAN`:
//! [`sqrt`] of a negative or NaN argument, [`sin_cos`] (and so [`sin`]
//! and [`cos`]) of a non-finite argument, and [`exp2_nonpositive`] of
//! NaN. Every other NaN is NaN with its bits not promised, whether it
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
//! Matrices, quaternions and angle helpers arrive with the first
//! consumer that needs them (anim decides its own), not before.
#![no_std]
#![forbid(unsafe_code)]

mod exp2;
mod lerp;
mod sqrt;
mod trig;
mod vec3;

pub use exp2::exp2_nonpositive;
pub use lerp::{lerp, lerp_vec3};
pub use sqrt::sqrt;
pub use trig::{cos, sin, sin_cos};
pub use vec3::{add, cross, dot, length, ma, normalize, reject, scale, sub};

/// A point or direction: `[x, y, z]`. The same type as
/// `contracts::Vec3`, named here so this crate needs no contracts edge.
pub type Vec3 = [f32; 3];
