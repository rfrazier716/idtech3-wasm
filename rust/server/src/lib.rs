//! The server host. So far snapshot selection (which entities a client is
//! sent, which areas it may see), snapshot pacing (when it is sent one) and
//! entity sectors (where linked entities are filed, which a box query finds)
//! and entity clipping (what a trace or contents probe hits).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod clip;
mod pacing;
mod sectors;
mod sight;

pub use clip::{ClipError, MAX_ENTITIES, NO_ENTITY, Scene, Shape, Solid, Tally, WORLD_ENTITY};

pub use pacing::{Client, Line, Turn, UDP_IP4_HEADER, UDP_IP6_HEADER};

pub use sectors::{Bounds, Found, SECTOR_DEPTH, Sectors};

pub use sight::{
    Audience, Entity, Footprint, LISTED_CLUSTERS, Picked, Picker, Portal, Refusal, Viewer,
};
