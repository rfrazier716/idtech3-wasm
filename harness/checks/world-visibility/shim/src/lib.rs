//! World-visibility check shim: the idt3_rs_sight_* surface over the rust/render world API, re-rooted here at E5 so the check never links the binder. Check-only; nothing shipped depends on it.
#![no_std]

extern crate alloc;

mod heap;
mod shim;

#[cfg(not(panic = "abort"))]
compile_error!("the check shim must be built with panic = \"abort\"");

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
