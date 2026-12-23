//! The server host. So far snapshot selection (which entities a client is
//! sent, which areas it may see) and snapshot pacing (when it is sent one).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod pacing;
mod sight;

pub use pacing::{Client, Line, Turn, UDP_IP4_HEADER, UDP_IP6_HEADER};

pub use sight::{
    Audience, Entity, Footprint, LISTED_CLUSTERS, Picked, Picker, Portal, Refusal, Viewer,
};
