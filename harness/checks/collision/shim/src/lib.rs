//! Collision check shim: the CM_* surface over the rust/collision domain API, re-rooted here at M7.3 when the seven unlinked idt3_rs_cm_* crossings retired from the product. Check-only; nothing shipped depends on it.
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
