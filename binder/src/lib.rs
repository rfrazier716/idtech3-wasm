//! Transition-only FFI between the C engine and Rust.
//!
//! So far this only proves that rustc output links into the Emscripten
//! build and can be measured. No engine behavior lives here.
#![no_std]

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

/// Called once from `Com_Init`, which checks the result. Remove when the
/// first real export replaces it.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_link_probe(x: u32) -> u32 {
    x.rotate_left(8) ^ 0x5253_0001
}
