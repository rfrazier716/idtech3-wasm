//! The renderer. So far: finding material definitions in the scripts of the
//! loaded packs. What a definition means is still decided in C.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod library;

pub use library::{MaterialLibrary, ScriptFault, ScriptSet};
