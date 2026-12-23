//! Transition-only FFI between the C engine and Rust.
//!
//! The rules for this crate are in `binder/README.md`, and every symbol
//! that crosses the boundary is listed in `binder/seams.toml`.
#![no_std]

extern crate alloc;

mod audio;
mod bans;
mod batch;
mod brightness;
mod bulletin;
mod challenges;
mod channel;
mod clip;
mod collision;
mod cubeface;
mod cull;
mod decal;
mod deform;
mod detail;
mod download;
mod farclip;
mod flare;
mod flood;
mod fog;
mod frustum;
mod guest;
mod half;
mod heap;
mod image;
mod info;
mod lettering;
mod light;
mod link;
mod listing;
mod material;
mod message;
mod motion;
mod noise;
mod order;
mod outbox;
mod overbright;
mod patch;
mod pattern;
mod placement;
mod portal;
#[cfg(feature = "rust-renderer")]
mod preview;
mod projection;
mod purity;
mod rcon;
mod rig;
mod roundup;
mod route;
mod seats;
mod sectors;
mod shrink;
mod sight;
mod sky;
mod snapshot;
mod sphere;
mod sprite;
mod stats;
mod status;
mod tangent;
mod tokens;
mod userinfo;
mod vantage;
mod vfs;
mod viewpoint;

// Unwinding would run through C frames.
#[cfg(not(panic = "abort"))]
compile_error!("the binder must be built with panic = \"abort\"");

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
