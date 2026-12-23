//! The server host. So far only snapshot selection: which entities a
//! client is sent, and which areas it may see.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod sight;

pub use sight::{
    Audience, Entity, Footprint, LISTED_CLUSTERS, Picked, Picker, Portal, Refusal, Viewer,
};
