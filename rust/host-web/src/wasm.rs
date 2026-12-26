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

use crate::contract::{EventQueue, HostEvent, KeyEvent};
use crate::engine_adapter::settle_frame;
use crate::heap::{Grow, Heap};
use runtime::EngineWiring;
use runtime::engine_step::StepFacts;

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
    wiring: EngineWiring,
    initialized: bool,
    last_settled: u32,
    last_requests: u32,
    last_rest: u32,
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
}

#[global_allocator]
static ALLOCATOR: HeapAllocator = HeapAllocator;

/// Panics trap. There is no unwinding across the shell
/// boundary and no stderr to print to; the shell sees a
/// `WebAssembly.RuntimeError` and reports the module dead.
/// Formatting the panic payload would allocate, which is
/// exactly what may have just failed.
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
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
        wiring: EngineWiring::new(48, 128, false),
        initialized: false,
        last_settled: 0,
        last_requests: 0,
        last_rest: 0,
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

/// Raw product entry step beside the Emscripten entry. The
/// first call settles init legs, later calls drain queued
/// host events as one FrameInput and settle one engine step
/// through EngineWiring. Subsystem settlement is still the
/// unit settlement: live client, server, renderer, sound,
/// and storage hosts compose here at the flip, and until
/// they do this export proves entry, input delivery, and
/// step ordering without claiming the shipped product has
/// flipped. Returns settled leg count; null returns 0.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_engine_step(handle: *mut HostState, now_ms: u32) -> u32 {
    let Some(state) = (unsafe { state_mut(handle) }) else {
        return 0;
    };
    if !state.initialized {
        state.initialized = true;
        let outcome = state.wiring.init(now_ms as i32, &mut ());
        state.last_settled = outcome.settled.len() as u32;
        state.last_requests = crate::engine_adapter::wiring_requests(&outcome).len() as u32;
        state.last_rest = 0;
        return state.last_settled;
    }
    let frame = state.events.drain_frame(now_ms);
    let (outcome, rest, requests) =
        settle_frame(&mut state.wiring, &frame, StepFacts::default(), &mut ());
    state.last_settled = outcome.settled.len() as u32;
    state.last_requests = requests.len() as u32;
    state.last_rest = rest.len() as u32;
    state.last_settled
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
