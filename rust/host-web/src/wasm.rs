//! Wasm export surface for the product crate (E1).
//!
//! The JS shell (`web/host.js`) instantiates this module with a
//! grouped import table and drives it through these exports.
//! The surface is deliberately small and versioned: buffer
//! ownership is explicit (`idt3_alloc`/`idt3_free` pairs), input
//! enters as values, and nothing here knows about the DOM.
//!
//! E1 proves the shape beside the product: allocator, queue,
//! and shell loading. Engine composition joins in later
//! milestones; the export names and ownership rules are the
//! contract that survives.

/// ABI version the JS shell checks before driving the module.
#[no_mangle]
pub extern "C" fn idt3_abi_version() -> u32 {
    1
}

/// Allocate `size` bytes at `align` for the shell to write
/// into. Pair with `idt3_free` at the same size and align.
/// Returns null on refusal.
#[no_mangle]
pub extern "C" fn idt3_alloc(size: u32, align: u32) -> *mut u8 {
    let _ = (size, align);
    unimplemented!("E1 executor fill: wasm alloc export")
}

/// Free a block from `idt3_alloc`.
#[no_mangle]
pub extern "C" fn idt3_free(ptr: *mut u8, size: u32, align: u32) {
    let _ = (ptr, size, align);
    unimplemented!("E1 executor fill: wasm free export")
}

/// Queue one keyboard transition into the host event queue.
/// `key` is an engine key number; flags are 0/1.
#[no_mangle]
pub extern "C" fn idt3_queue_key(key: u32, down: u32, repeat: u32, time_ms: u32) {
    let _ = (key, down, repeat, time_ms);
    unimplemented!("E1 executor fill: wasm key queue export")
}

/// Drain the queue as one frame; returns how many events the
/// frame carried. E1 proves the round trip; frame contents
/// join engine composition later.
#[no_mangle]
pub extern "C" fn idt3_drain_frame(now_ms: u32) -> u32 {
    let _ = now_ms;
    unimplemented!("E1 executor fill: wasm drain export")
}

/// Events dropped to queue overflow since module start.
#[no_mangle]
pub extern "C" fn idt3_dropped() -> u32 {
    unimplemented!("E1 executor fill: wasm dropped export")
}
