//! Deterministic float helpers the trajectories and error decay share,
//! public so a game evaluating its own curves gets the same bits.
//!
//! The implementations live in the foundation crate
//! `deterministic-math`: argument reduction and fixed polynomials,
//! every step a single IEEE 754 `+ - * /` in a fixed order, which
//! pins the bits on every target. They are not correctly rounded;
//! the bound each one promises is in its doc there and checked
//! against `std` in that crate's tests.
//!
//! This crate still does not depend on movement, so a game can
//! delete either crate without the other; both depend on the
//! foundation leaf instead of duplicating the arithmetic.

pub use deterministic_math::{cos, exp2_nonpositive, lerp_vec3 as lerp, ma, scale, sin, sin_cos};
