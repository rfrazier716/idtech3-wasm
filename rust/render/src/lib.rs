//! The renderer. So far: finding material definitions in the scripts of the
//! loaded packs, the shape of impact marks, the light at a point, and the
//! size and tags of models. What a definition means, and all drawing, is still
//! C.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod decal;
mod library;
mod light;
mod rig;
mod vector;

pub use decal::{MarkedWorld, Pieces, Plane, Projection, Room, Shape, Unusable};
pub use library::{MaterialLibrary, ScriptFault, ScriptSet};
pub use light::{Lamp, Light, LightGrid, Sample, Spacing};
pub use rig::Rig;
pub use vector::Vec3;
