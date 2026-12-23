//! The server host. So far snapshot selection (which entities a client is
//! sent, which areas it may see), snapshot pacing (when it is sent one) and
//! entity sectors (where linked entities are filed, which a box query finds)
//! entity clipping (what a trace or contents probe hits), entity linking
//! (size, box, areas and clusters of a linked entity) and the game's line of
//! sight (whether one point may see another) and the snapshot message
//! (what the chosen frame is written against and how).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod clip;
mod link;
mod pacing;
mod report;
mod sectors;
mod sight;
mod vantage;

pub use clip::{ClipError, MAX_ENTITIES, NO_ENTITY, Scene, Shape, Solid, Tally, WORLD_ENTITY};

pub use link::{
    Body, Home, KEPT_CLUSTERS, MAX_LEAVES, Placement, SOLID_BMODEL, home, place, settle,
};

pub use pacing::{Client, Line, Turn, UDP_IP4_HEADER, UDP_IP6_HEADER};

pub use report::{
    BadNumber, Basis, Client as Recipient, Frame, Header, KEPT_FRAMES, Ring, Span,
    write as write_snapshot,
};

pub use sectors::{Bounds, Found, SECTOR_DEPTH, Sectors};

pub use sight::{
    Audience, Entity, Footprint, LISTED_CLUSTERS, Picked, Picker, Portal, Refusal, Viewer,
};

pub use vantage::{Blind, Doors, Glance, glance};
