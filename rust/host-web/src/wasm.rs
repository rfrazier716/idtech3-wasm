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
//!
//! Host state is handle-based. The shell calls `idt3_create`
//! once, passes the returned opaque handle back to every
//! stateful export, and calls `idt3_destroy` at teardown.
//! Handles are independent: two live handles share nothing
//! but the allocator. A null handle is safe everywhere:
//! queue and destroy are no-ops, drain and dropped return 0.
//! Using a handle after destroy, or destroying one twice, is
//! a shell bug with the same standing as a double free.
//!
//! Memory layout: the linker places static data and the stack
//! first and exports `__heap_base` at the first address past
//! both. The heap starts there and only ever grows memory
//! upward, so heap blocks cannot collide with module data or
//! stack. Nothing else in the module writes above
//! `__heap_base` except through this allocator.

use alloc::boxed::Box;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::composition::EngineComposition;
use crate::contract::{EventQueue, HostEvent, HostRequest, KeyEvent};
use crate::gl_imports::GlImports;
use crate::heap::{Grow, Heap};
use crate::wire::{decode_frame_input, encode_host_requests};

const PAGE_SIZE: usize = 65536;

/// Host events buffered between shell arrivals and the next
/// drain. Overflow drops oldest and counts, per the contract;
/// 1024 is far past one frame of keyboard input and exists to
/// bound a stalled tab, not to shape normal play.
const EVENT_QUEUE_CAPACITY: usize = 1024;

unsafe extern "C" {
    /// First address past static data and stack, defined by
    /// the wasm linker. Only its address is used.
    static __heap_base: u8;
}

fn heap_base() -> usize {
    &raw const __heap_base as usize
}

/// `memory.grow` backing for the heap. Tracks the end the
/// heap last saw so growth already covered by the module's
/// initial memory is not grown again: the first allocation
/// usually fits in pages the linker already reserved.
struct WasmMemory {
    end: usize,
}

impl Grow for WasmMemory {
    fn grow(&mut self, bytes: usize) -> Option<usize> {
        let want = self.end.checked_add(bytes)?;
        let current = core::arch::wasm32::memory_size(0) * PAGE_SIZE;
        if want <= current {
            self.end = current;
            return Some(current);
        }
        let pages = (want - current).div_ceil(PAGE_SIZE);
        let previous = core::arch::wasm32::memory_grow(0, pages);
        if previous == usize::MAX {
            return None;
        }
        self.end = (previous + pages) * PAGE_SIZE;
        Some(self.end)
    }
}

/// Single-threaded cell behind a spinlock. Wasm here runs on
/// one thread and the shell never re-enters an export while
/// another is running, so the lock is uncontended in correct
/// use; it exists to make the heap static sound to name, and
/// to turn a future re-entrancy bug into a hang the harness
/// catches rather than silent corruption. The safety
/// argument: every access goes through `with`, which holds
/// the lock for the whole closure, and closures never call
/// back into code that takes the same lock (allocation does
/// not allocate).
struct Locked<T> {
    locked: AtomicBool,
    value: UnsafeCell<Option<T>>,
}

// SAFETY: access is serialized by the spinlock in `with`;
// the module is single-threaded, so no other thread can race
// the cell while the lock is held.
unsafe impl<T> Sync for Locked<T> {}

impl<T> Locked<T> {
    const fn new() -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(None),
        }
    }

    fn with<R>(&self, init: impl FnOnce() -> T, f: impl FnOnce(&mut T) -> R) -> R {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        // SAFETY: the lock is held, so this is the only live
        // reference to the cell.
        let slot = unsafe { &mut *self.value.get() };
        let value = slot.get_or_insert_with(init);
        let result = f(value);
        self.locked.store(false, Ordering::Release);
        result
    }
}

/// The one interior-mutable static in the product, and the
/// single named exemption in the no-globals guardrail.
/// `GlobalAlloc` is static by language design: the allocator
/// is reached through a `#[global_allocator]` static, so the
/// heap behind it cannot be handle-based the way host state
/// is. Exactly one such static is the honest price of owning
/// the heap once libc leaves. The guardrail allows this
/// name, in this file, once, and rejects everything else.
static HEAP: Locked<Heap<WasmMemory>> = Locked::new();

fn with_heap<R>(f: impl FnOnce(&mut Heap<WasmMemory>) -> R) -> R {
    HEAP.with(
        || {
            let base = heap_base();
            Heap::new(base, WasmMemory { end: base })
        },
        f,
    )
}

/// Opaque host state behind the handle exports. The shell
/// holds only the pointer; layout is not part of the ABI.
pub struct HostState {
    events: EventQueue,
    composition: EngineComposition<GlImports>,
    last_settled: u32,
    last_requests: u32,
    last_rest: u32,
    pending_requests: alloc::vec::Vec<HostRequest>,
    request_bytes: alloc::vec::Vec<u8>,
    #[cfg(feature = "harness")]
    steps: u32,
    #[cfg(feature = "harness")]
    probe_bytes: alloc::vec::Vec<u8>,
}

/// Borrow the state behind a handle, if any.
///
/// # Safety
/// A non-null handle must come from `idt3_create`, must not
/// have been destroyed, and must not be borrowed re-entrantly
/// while another export on the same handle is running. The
/// shell contract in the module docs is what guarantees this.
unsafe fn state_mut<'a>(handle: *mut HostState) -> Option<&'a mut HostState> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: the caller contract above makes this the
        // only live reference for the export's duration.
        Some(unsafe { &mut *handle })
    }
}

/// Global allocator over the heap above `__heap_base`.
/// Allocation failure returns null; `alloc` then reports
/// through the alloc error path, which panics and traps.
struct HeapAllocator;

unsafe impl GlobalAlloc for HeapAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        with_heap(|heap| heap.alloc(layout))
            .map(|addr| addr as *mut u8)
            .unwrap_or(core::ptr::null_mut())
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        with_heap(|heap| heap.dealloc(ptr as usize, layout));
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        with_heap(|heap| heap.realloc(ptr as usize, layout, new_size))
            .map(|addr| addr as *mut u8)
            .unwrap_or(core::ptr::null_mut())
    }
}

#[global_allocator]
static ALLOCATOR: HeapAllocator = HeapAllocator;

#[link(wasm_import_module = "log")]
unsafe extern "C" {
    /// One UTF-8 line to the shell's console.
    #[link_name = "write"]
    fn log_write(ptr: *const u8, len: usize);
}

/// Fixed-size text buffer for the panic line: formatting into
/// it never allocates, and text past the end is dropped at a
/// character boundary.
struct PanicLine {
    bytes: [u8; 512],
    len: usize,
}

impl core::fmt::Write for PanicLine {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let mut take = text.len().min(self.bytes.len() - self.len);
        while !text.is_char_boundary(take) {
            take -= 1;
        }
        self.bytes[self.len..self.len + take].copy_from_slice(&text.as_bytes()[..take]);
        self.len += take;
        if take < text.len() {
            return Err(core::fmt::Error);
        }
        Ok(())
    }
}

/// Panics write their location and message to the shell's log,
/// then trap. There is no unwinding across the shell boundary;
/// the shell sees a `WebAssembly.RuntimeError` and reports the
/// module dead. The line is formatted on the stack, because the
/// allocator may be exactly what just failed.
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    let mut line = PanicLine {
        bytes: [0; 512],
        len: 0,
    };
    // A message longer than the buffer is cut short, not lost.
    let _ = core::fmt::Write::write_fmt(&mut line, format_args!("host-web: {info}"));
    // SAFETY: the pointer and length describe the live local
    // buffer, and the import only reads it.
    unsafe { log_write(line.bytes.as_ptr(), line.len) };
    core::arch::wasm32::unreachable()
}

/// ABI version the JS shell checks before driving the module.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_abi_version() -> u32 {
    1
}

/// Allocate `size` bytes at `align` for the shell to write
/// into. Pair with `idt3_free` at the same size and align.
/// Returns null on refusal.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_alloc(size: u32, align: u32) -> *mut u8 {
    let Ok(layout) = Layout::from_size_align(size as usize, align as usize) else {
        return core::ptr::null_mut();
    };
    // SAFETY: layout came from the shell's size/align pair and
    // was just validated; the returned block is the shell's
    // until it pairs this with idt3_free at the same pair.
    unsafe { ALLOCATOR.alloc(layout) }
}

/// Free a block from `idt3_alloc`.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_free(ptr: *mut u8, size: u32, align: u32) {
    if ptr.is_null() || size == 0 {
        return;
    }
    let Ok(layout) = Layout::from_size_align(size as usize, align as usize) else {
        return;
    };
    // SAFETY: the shell contract pairs this with idt3_alloc at
    // the same size and align; a mismatched pair is shell UB
    // the same way a mismatched free is in C.
    unsafe { ALLOCATOR.dealloc(ptr, layout) }
}

/// Create one host state and return its opaque handle. The
/// shell owns the handle until it pairs this with
/// `idt3_destroy`. Allocation failure traps through the
/// global allocator's error path rather than returning null;
/// the null handle exists so the other exports have a safe
/// no-state value, not as a create failure report.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_create() -> *mut HostState {
    Box::into_raw(Box::new(HostState {
        events: EventQueue::new(EVENT_QUEUE_CAPACITY),
        composition: EngineComposition::new(|| GlImports),
        last_settled: 0,
        last_requests: 0,
        last_rest: 0,
        pending_requests: alloc::vec::Vec::new(),
        request_bytes: alloc::vec::Vec::new(),
        #[cfg(feature = "harness")]
        steps: 0,
        #[cfg(feature = "harness")]
        probe_bytes: alloc::vec::Vec::new(),
    }))
}

/// Destroy a handle from `idt3_create`, freeing its state.
/// A null handle is a no-op. Destroying a handle twice, or
/// using it afterwards, is a shell bug.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_destroy(handle: *mut HostState) {
    if handle.is_null() {
        return;
    }
    // SAFETY: the shell contract pairs this with exactly one
    // idt3_create and no use after destroy, so reclaiming the
    // box frees the state exactly once.
    drop(unsafe { Box::from_raw(handle) });
}

/// Queue one keyboard transition into the handle's event
/// queue. `key` is an engine key number; flags are 0/1. A
/// null handle is a no-op.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_queue_key(
    handle: *mut HostState,
    key: u32,
    down: u32,
    repeat: u32,
    time_ms: u32,
) {
    // Engine key numbers fit u16 (MAX_KEYS is 372); a larger
    // value is a shell bug, dropped rather than truncated
    // into a different key.
    let Ok(key) = u16::try_from(key) else {
        return;
    };
    // SAFETY: handle validity is the shell contract; null is
    // handled inside state_mut.
    if let Some(state) = unsafe { state_mut(handle) } {
        state.events.push_event(HostEvent::Key(KeyEvent {
            key,
            down: down != 0,
            repeat: repeat != 0,
            time_ms,
        }));
    }
}

/// Drain the handle's queue as one frame; returns how many
/// events the frame carried. A null handle returns 0. E1
/// proves the round trip; frame contents join engine
/// composition later.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_drain_frame(handle: *mut HostState, now_ms: u32) -> u32 {
    // SAFETY: handle validity is the shell contract; null is
    // handled inside state_mut.
    match unsafe { state_mut(handle) } {
        Some(state) => state.events.drain_frame(now_ms).events.len() as u32,
        None => 0,
    }
}

/// Events dropped to queue overflow on this handle since
/// create. A null handle returns 0.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_dropped(handle: *mut HostState) -> u32 {
    // SAFETY: handle validity is the shell contract; null is
    // handled inside state_mut.
    match unsafe { state_mut(handle) } {
        Some(state) => state.events.dropped().min(u32::MAX as u64) as u32,
        None => 0,
    }
}

/// Raw product entry step beside the Emscripten entry.
/// Drains queued host events as one FrameInput and settles
/// one composed step: engine legs, renderer, audio DMA,
/// client input, server clocks, storage, AVI, and Mumble
/// settle live in `EngineComposition`. Host requests from
/// the step queue for `idt3_take_requests`. Returns
/// settled leg count; null returns 0.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_engine_step(handle: *mut HostState, now_ms: u32) -> u32 {
    let Some(state) = (unsafe { state_mut(handle) }) else {
        return 0;
    };
    let frame = state.events.drain_frame(now_ms);
    state.last_rest = 0; // composition settles every event leg
    let (settled, requests) = state.composition.step_owned(frame);
    #[cfg(feature = "harness")]
    {
        state.steps += 1;
    }
    state.last_settled = settled as u32;
    state.last_requests = requests.len() as u32;
    state.pending_requests.extend(requests);
    state.last_settled
}

/// Queue one whole FrameInput encoded by the shell wire
/// codec (`web/host.js` `encodeFrameInput`) and settle it
/// as one composed step. Returns settled leg count, or
/// u32::MAX on a decode refusal (bad magic, version, tag,
/// truncation, trailing bytes): the shell bug is loud,
/// never a silently dropped frame.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_queue_frame(handle: *mut HostState, ptr: *const u8, len: u32) -> u32 {
    let Some(state) = (unsafe { state_mut(handle) }) else {
        return 0;
    };
    if ptr.is_null() {
        return u32::MAX;
    }
    // SAFETY: shell contract: ptr/len name a live buffer
    // the shell allocated with idt3_alloc and has not freed.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len as usize) };
    let Ok(frame) = decode_frame_input(bytes) else {
        return u32::MAX;
    };
    state.last_rest = 0; // composition settles every event leg
    let (settled, requests) = state.composition.step_owned(frame);
    #[cfg(feature = "harness")]
    {
        state.steps += 1;
    }
    state.last_settled = settled as u32;
    state.last_requests = requests.len() as u32;
    state.pending_requests.extend(requests);
    state.last_settled
}

/// Encode pending host requests into the handle buffer
/// and return its length. The shell reads
/// `idt3_requests_ptr` bytes and decodes with
/// `decodeHostRequests`; the buffer lives until the next
/// take or step on this handle.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_take_requests(handle: *mut HostState) -> u32 {
    let Some(state) = (unsafe { state_mut(handle) }) else {
        return 0;
    };
    let requests = core::mem::take(&mut state.pending_requests);
    state.request_bytes = encode_host_requests(&requests);
    state.request_bytes.len() as u32
}

/// Pointer to the encoded request buffer from the last
/// `idt3_take_requests`. Null handle returns null.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_requests_ptr(handle: *mut HostState) -> *const u8 {
    match unsafe { state_mut(handle) } {
        Some(state) => state.request_bytes.as_ptr(),
        None => core::ptr::null(),
    }
}

/// Report the host DMA position in samples (played frames
/// folded into the ring by the shell, times channels):
/// the mixer clock shape `SNDDMA_GetDMAPos` settled.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_note_dma(handle: *mut HostState, dma_pos_samples: i32) {
    if let Some(state) = unsafe { state_mut(handle) } {
        state.composition.note_dma_position(dma_pos_samples);
    }
}

/// Host requests produced by the last engine step.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_engine_requests(handle: *mut HostState) -> u32 {
    match unsafe { state_mut(handle) } {
        Some(state) => state.last_requests,
        None => 0,
    }
}

/// Non-system host events left for owning subsystems by the
/// last engine step (GL context, audio, storage, clipboard).
#[unsafe(no_mangle)]
pub extern "C" fn idt3_engine_rest(handle: *mut HostState) -> u32 {
    match unsafe { state_mut(handle) } {
        Some(state) => state.last_rest,
        None => 0,
    }
}

/// Queue one console command line (UTF-8) for the next
/// composed step: config/command execution at raw entry.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_queue_command(handle: *mut HostState, ptr: *const u8, len: u32) {
    let Some(state) = (unsafe { state_mut(handle) }) else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    // SAFETY: shell contract as idt3_queue_frame.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len as usize) };
    state
        .composition
        .queue_command(&alloc::string::String::from_utf8_lossy(bytes));
}

/// Debug build only: encode the read-only state probe
/// (`crate::probe`) as JSON into the handle's probe buffer
/// and return its length; `idt3_probe_ptr` points at it.
/// Probing reads composition state and changes nothing.
#[cfg(feature = "harness")]
#[unsafe(no_mangle)]
pub extern "C" fn idt3_probe(handle: *mut HostState) -> u32 {
    let Some(state) = (unsafe { state_mut(handle) }) else {
        return 0;
    };
    let heap = (core::arch::wasm32::memory_size(0) * PAGE_SIZE) as u64;
    state.probe_bytes = crate::probe::probe(&state.composition, state.steps, heap).into_bytes();
    state.probe_bytes.len() as u32
}

/// Debug build only: the buffer from the last `idt3_probe`.
#[cfg(feature = "harness")]
#[unsafe(no_mangle)]
pub extern "C" fn idt3_probe_ptr(handle: *mut HostState) -> *const u8 {
    match unsafe { state_mut(handle) } {
        Some(state) => state.probe_bytes.as_ptr(),
        None => core::ptr::null(),
    }
}
