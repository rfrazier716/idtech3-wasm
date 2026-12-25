//! Transition-only FFI between the C engine and Rust.
//!
//! The rules for this crate are in `binder/README.md`, and every symbol
//! that crosses the boundary is listed in `binder/seams.toml`.
#![no_std]

extern crate alloc;

mod audio;
#[cfg(feature = "cbot")]
mod cbot;
mod channel;
mod collision;
mod console;
mod gl;
mod guest;
mod heap;
mod info;
#[cfg(feature = "legacy-renderer")]
mod legacy;
mod message;
mod pattern;
#[cfg(feature = "rust-pc")]
mod pc;
mod renderer;
mod server_host;
mod stats;
mod tokens;
mod vfs;

// Unwinding would run through C frames.
#[cfg(not(panic = "abort"))]
compile_error!("the binder must be built with panic = \"abort\"");

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
