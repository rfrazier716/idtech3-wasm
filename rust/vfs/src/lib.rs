//! Which file a game path means, and what is in it.
//!
//! [`Mounts`] is the search order over packs (pk3 files) and directories. It
//! applies the rules of pure servers and remembers which packs were used.
//! [`Pack`] is the directory of one pk3, [`PackedFile`] reads a file out of it,
//! and [`Listing`] collects names.
//!
//! Nothing here opens a file. The host mounts things under numbers of its own
//! choosing, tries the directories a lookup names, and hands over the parts of
//! a pk3 that are asked for. Paths are bytes; no encoding is assumed.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod digest;
mod identity;
mod listing;
mod mounts;
mod pack;
mod packed_file;
mod path;
mod pattern;
mod server;
pub mod storage;
mod store;

pub use digest::checksum_bytes as block_checksum;
pub use identity::md5_hex;
pub use listing::Listing;
pub use mounts::{Candidate, MountId, Mounts, Query, References, Summary};
pub use pack::{Directory, Extent, Pack, TAIL};
pub use packed_file::{Damaged, PART, PackedFile, Progress, Request};
pub use pattern::{matches as path_matches, matches_name};
pub use server::ServerPack;
pub use store::{
    MemoryPackStore, PackHandle, PackReadError, PackStore, ReadStats, open_pack, read_vec,
};
