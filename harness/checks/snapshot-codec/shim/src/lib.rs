//! Snapshot-codec check shim: the MSG_* codec surface over the rust/netcode domain API, re-rooted here at M7.3 when idt3_rs_msg_* left the product. Check-only; nothing shipped depends on it.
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
