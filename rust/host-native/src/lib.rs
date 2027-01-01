//! Native host adapters: pack files read from the filesystem.
#![forbid(unsafe_code)]

mod packs;

pub use packs::FsPackStore;
