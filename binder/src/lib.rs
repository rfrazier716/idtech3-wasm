//! Transition-only FFI between the C engine and Rust.
//!
//! The rules for this crate are in `binder/README.md`, and every symbol
//! that crosses the boundary is listed in `binder/seams.toml`.
//!
//! So far this only proves that rustc output links into the Emscripten
//! build and can be measured. No engine behavior lives here.
#![no_std]

use abi::Word;

// Unwinding would run through C frames.
#[cfg(not(panic = "abort"))]
compile_error!("the binder must be built with panic = \"abort\"");

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

/// Called once from `Com_Init`, which checks the result. Remove when the
/// first real export replaces it.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_link_probe(x: u32) -> u32 {
    Word::from_u32(x).as_u32().rotate_left(8) ^ 0x5253_0001
}
