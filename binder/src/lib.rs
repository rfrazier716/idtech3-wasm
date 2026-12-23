//! Transition-only FFI between the C engine and Rust.
//!
//! The rules for this crate are in `binder/README.md`, and every symbol
//! that crosses the boundary is listed in `binder/seams.toml`.
#![no_std]

extern crate alloc;

mod audio;
mod bans;
mod bulletin;
mod challenges;
mod channel;
mod clip;
mod collision;
mod console;
mod download;
mod flood;
mod gl;
mod guest;
mod heap;
mod info;
#[cfg(feature = "legacy-renderer")]
mod legacy;
mod link;
mod listing;
mod lobby;
mod message;
mod outbox;
mod pattern;
mod purity;
mod rcon;
mod renderer;
mod route;
mod seats;
mod sectors;
mod snapshot;
mod stats;
mod status;
mod tokens;
mod userinfo;
mod vantage;
mod vfs;

// Unwinding would run through C frames.
#[cfg(not(panic = "abort"))]
compile_error!("the binder must be built with panic = \"abort\"");

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
