//! Readers for the file formats of content packs. They check sizes and
//! borrow the file; what the records mean is up to their users.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod avi;
pub mod bsp;
mod fields;
pub mod image;
pub mod model;
pub mod ogg;
pub mod opus;
pub mod roq;
pub mod script;
pub mod tokens;
pub mod vorbis;
pub mod wav;
pub mod words;
