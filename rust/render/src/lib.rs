//! The renderer. So far: finding material definitions in the scripts of the
//! loaded packs, and the shape of impact marks. What a definition means, and
//! all drawing, is still C.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod decal;
mod library;
mod vector;

pub use decal::{MarkedWorld, Pieces, Plane, Projection, Room, Shape, Unusable};
pub use library::{MaterialLibrary, ScriptFault, ScriptSet};
pub use vector::Vec3;
