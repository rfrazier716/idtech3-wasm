//! Vector arithmetic the primitives share, public so a game calling
//! them can build wish directions with the same bits.
//!
//! The implementations live in the foundation crate
//! `deterministic-math` (correctly rounded [`sqrt`], single
//! `+ - * /` steps elsewhere, same bits on every target); this
//! module re-exports them so the public API is unchanged.

pub use deterministic_math::{add, cross, dot, length, ma, normalize, reject, scale, sqrt, sub};
