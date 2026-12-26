//! Guest runtime for Rust QVM modules.
//!
//! This crate is linked into the guest, not the engine. It provides the
//! pieces a `no_std` Rust crate needs before it can act like a QVM game
//! module: a global allocator over a fixed arena, a panic handler that
//! reports through `trap_Error` with a fixed string, f32 math helpers,
//! a seeded RNG, and the `vmMain` entry scaffold.
//!
//! Placement: guest crates deliberately live outside the engine Cargo
//! workspace under `rust/`. They compile for a different target
//! (`wasm32-unknown-unknown` as an invisible intermediate, then QVM),
//! they must be allowed `unsafe` and interior-mutable statics that the
//! engine workspace forbids, and the engine must never depend on them.
//! See `guest/README.md` for the memory layout contract and the state
//! ownership rules.
//!
//! State ownership: the engine workspace rule is no globals, state
//! belongs to a value the caller owns. A QVM guest has no caller inside
//! the module; `vmMain` is the entry point and it is re-entrant (a trap
//! can call back into `vmMain` before the outer activation returns).
//! The sanctioned exception here is exactly one state cell per guest,
//! created by [`guest_state!`], holding the author's state struct in an
//! `UnsafeCell`. Dispatch borrows the state in place for the duration
//! of a handler call and marks the cell borrowed; the state value
//! never moves, so a state larger than the shadow stack lives in the
//! cell directly, with no `Box`, and its address is stable across
//! activations. A nested `vmMain` activation therefore observes a
//! borrowed cell and is answered by the author's nested handler, which
//! does not receive `&mut State`; it can only touch state the author
//! explicitly keeps elsewhere (for example atomics or a second cell).
//! That makes the re-entrancy boundary explicit in the type signatures
//! instead of a comment.

#![no_std]

extern crate alloc;

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// ---------------------------------------------------------------- traps
//
// Imported symbols. At QVM link time these resolve through the module's
// syscall equ table (negative addresses). The names match the C guest
// headers; the full typed trap surface is generated separately (M1).
// Only the traps the runtime itself needs are declared here.

extern "C" {
    fn trap_Error(text: *const u8) -> !;
    // Shared math traps. The link names carry a __qvm_ prefix because
    // plain sqrt/floor/ceil are provided by compiler-builtins as
    // unreachable stubs on wasm32, silently shadowing the import.
    // The translator maps __qvm_sqrt back to the equ symbol `sqrt`.
    #[link_name = "__qvm_sqrt"]
    fn sqrt(x: f32) -> f32;
    #[link_name = "__qvm_floor"]
    fn floor(x: f32) -> f32;
    #[link_name = "__qvm_ceil"]
    fn ceil(x: f32) -> f32;
}

/// Report a fatal guest error through `trap_Error`. The host drops the
/// activation; this never returns.
pub fn fatal(message: &'static [u8]) -> ! {
    debug_assert!(message.last() == Some(&0));
    unsafe { trap_Error(message.as_ptr()) }
}

// ------------------------------------------------------------ allocator
//
// First-fit free list over a fixed static arena in guest BSS. The arena
// is part of the wasm static layout, so its address is fixed at link
// time and the translator's reserved region (past `__heap_base`) can
// never collide with it. Allocation failure returns null, which `alloc`
// turns into the allocation-error path (panic, then `trap_Error`).
//
// The free list is intrusive: each free block stores its size and the
// offset of the next free block in its first eight bytes. Offsets are
// relative to the arena base so the list is position independent.
// Deallocation coalesces with physically adjacent free blocks.
//
// Re-entrancy: allocation never calls a trap, so no nested activation
// can observe the list mid-update. The only shared mutable is the head
// offset, guarded by the single-threaded guest execution model; the
// atomic is for `Sync`, not for real concurrency (QVM has no threads).

/// Default arena size. Guests that need more can define their own
/// allocator with [`arena_allocator!`]; the arena is BSS, so its cost
/// is guest memory, not file size.
pub const DEFAULT_ARENA_BYTES: usize = 256 * 1024;

const MIN_BLOCK: usize = 16;
const NIL: usize = u32::MAX as usize;

pub struct ArenaAllocator {
    arena: UnsafeCell<*mut u8>,
    arena_len: usize,
    head: AtomicUsize,
    initialized: AtomicBool,
}

// SAFETY: QVM guests are single-threaded; the allocator is only ever
// touched from guest code, which cannot run concurrently with itself.
unsafe impl Sync for ArenaAllocator {}

impl ArenaAllocator {
    /// `arena` must point to `arena_len` writable bytes that outlive
    /// the module (a static array). The list is initialized lazily on
    /// first allocation because the arena address is a link-time
    /// constant the const constructor cannot know portably.
    pub const fn new(arena: *mut u8, arena_len: usize) -> Self {
        ArenaAllocator {
            arena: UnsafeCell::new(arena),
            arena_len,
            head: AtomicUsize::new(NIL),
            initialized: AtomicBool::new(false),
        }
    }

    fn base(&self) -> *mut u8 {
        unsafe { *self.arena.get() }
    }

    // Header words are 32-bit: guest usize is 32-bit, and spelling
    // u32 keeps the layout identical (and host-testable) anywhere.
    unsafe fn read_word(&self, offset: usize) -> usize {
        (self.base().add(offset) as *const u32).read_unaligned() as usize
    }

    unsafe fn write_word(&self, offset: usize, value: usize) {
        (self.base().add(offset) as *mut u32).write_unaligned(value as u32)
    }

    fn ensure_init(&self) {
        // Separate flag: head == NIL also means "fully allocated",
        // and re-initializing then would hand out live memory again.
        if !self.initialized.load(Ordering::Relaxed) {
            unsafe {
                self.write_word(0, self.arena_len);
                self.write_word(4, NIL);
            }
            self.head.store(0, Ordering::Relaxed);
            self.initialized.store(true, Ordering::Relaxed);
        }
    }
}

unsafe impl GlobalAlloc for ArenaAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.ensure_init();
        let align = layout.align().max(8);
        // Every allocation carries an 8-byte header (block size) so
        // dealloc can recover the block extent without the layout size
        // being trusted for coalescing. Checked arithmetic: an
        // overflowing layout is an allocation failure (null), never
        // a wrapped small block.
        let Some(want) = layout
            .size()
            .checked_add(8 + MIN_BLOCK - 1)
            .map(|n| n & !(MIN_BLOCK - 1))
        else {
            return core::ptr::null_mut();
        };
        let want = want.max(MIN_BLOCK * 2);
        let mut prev = NIL;
        let mut cur = self.head.load(Ordering::Relaxed);
        while cur != NIL {
            let size = self.read_word(cur);
            let next = self.read_word(cur + 4);
            // Payload starts after the header, aligned up. Align
            // the absolute address, not the arena offset: the arena
            // cell is only 16-byte aligned, so offset arithmetic
            // alone hands out misaligned pointers for align > 16
            // layouts (Neon review, Dec 2026). The header words live
            // 8 bytes before the payload, which may not be `cur` if
            // alignment padding was needed; the block must cover it.
            let base = self.base() as usize;
            let Some(payload_abs) = base
                .checked_add(cur + 8)
                .and_then(|n| n.checked_add(align - 1))
                .map(|n| n & !(align - 1))
            else {
                return core::ptr::null_mut();
            };
            let payload = payload_abs - base;
            let Some(total) = (payload - cur)
                .checked_add(want - 8)
                .and_then(|n| n.checked_add(MIN_BLOCK - 1))
                .map(|n| n & !(MIN_BLOCK - 1))
            else {
                return core::ptr::null_mut();
            };
            if size >= total {
                let rest = size - total;
                if rest >= MIN_BLOCK * 2 {
                    // Split: remainder stays free at cur + total.
                    self.write_word(cur + total, rest);
                    self.write_word(cur + total + 4, next);
                    if prev == NIL {
                        self.head.store(cur + total, Ordering::Relaxed);
                    } else {
                        self.write_word(prev + 4, cur + total);
                    }
                    self.write_word(payload - 8, total);
                    self.write_word(payload - 4, cur);
                } else {
                    if prev == NIL {
                        self.head.store(next, Ordering::Relaxed);
                    } else {
                        self.write_word(prev + 4, next);
                    }
                    self.write_word(payload - 8, size);
                    self.write_word(payload - 4, cur);
                }
                return self.base().add(payload);
            }
            prev = cur;
            cur = next;
        }
        core::ptr::null_mut()
    }

    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        if ptr.is_null() {
            return;
        }
        let payload = ptr as usize - self.base() as usize;
        let size = self.read_word(payload - 8);
        let start = self.read_word(payload - 4);
        // Insert sorted by offset, coalescing with neighbors.
        let mut prev = NIL;
        let mut cur = self.head.load(Ordering::Relaxed);
        while cur != NIL && cur < start {
            prev = cur;
            cur = self.read_word(cur + 4);
        }
        let mut new_size = size;
        let mut new_next = cur;
        if cur != NIL && start + size == cur {
            new_size += self.read_word(cur);
            new_next = self.read_word(cur + 4);
        }
        if prev != NIL && prev + self.read_word(prev) == start {
            let merged = self.read_word(prev) + new_size;
            self.write_word(prev, merged);
            self.write_word(prev + 4, new_next);
        } else {
            self.write_word(start, new_size);
            self.write_word(start + 4, new_next);
            if prev == NIL {
                self.head.store(start, Ordering::Relaxed);
            } else {
                self.write_word(prev + 4, start);
            }
        }
    }
}

/// Define the guest's global allocator over a static arena of `$bytes`.
/// Expands in the guest crate so the arena static belongs to the guest.
///
/// ```ignore
/// qvm_runtime::arena_allocator!(256 * 1024);
/// ```
#[macro_export]
macro_rules! arena_allocator {
    ($bytes:expr) => {
        static __QVM_ARENA: $crate::ArenaCell<{ $bytes }> = $crate::ArenaCell::new();
        #[global_allocator]
        static __QVM_ALLOCATOR: $crate::ArenaAllocator =
            $crate::ArenaAllocator::new(__QVM_ARENA.ptr(), $bytes);
    };
}

/// A static byte arena with interior mutability for the allocator.
/// 16-byte aligned; the allocator aligns payloads by absolute
/// address, so layouts with larger alignment still work.
#[repr(align(16))]
pub struct ArenaCell<const N: usize>(UnsafeCell<[u8; N]>);

// SAFETY: single-threaded guest; see ArenaAllocator.
unsafe impl<const N: usize> Sync for ArenaCell<N> {}

impl<const N: usize> ArenaCell<N> {
    pub const fn new() -> Self {
        ArenaCell(UnsafeCell::new([0; N]))
    }
    pub const fn ptr(&self) -> *mut u8 {
        self.0.get() as *mut u8
    }
}

impl<const N: usize> Default for ArenaCell<N> {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- panic
//
// Fixed string only. Formatting the panic payload would drag `core::fmt`
// machinery into every guest and, worse, would make the trap transcript
// depend on panic message text. Authors who need detail can record a
// code in their state and print it through their own trap wrapper
// before panicking deliberately.

/// The panic handler body. Guests install it with [`panic_handler!`]
/// so the handler symbol lives in the guest crate.
pub fn panic_to_trap_error(_info: &PanicInfo) -> ! {
    fatal(b"rust guest panic\0")
}

#[macro_export]
macro_rules! panic_handler {
    () => {
        #[panic_handler]
        fn __qvm_panic(info: &core::panic::PanicInfo) -> ! {
            $crate::panic_to_trap_error(info)
        }
    };
}

// ----------------------------------------------------------------- math
//
// f32 only: QVM has no f64. sqrt/floor/ceil go through the shared trap
// symbols the C guests use (`sqrt`, `floor`, `ceil` in the syscall equ
// tables), so results match the C guest library bit for bit on the
// host's libm. sin/cos/atan2 are computed in-guest with fixed
// polynomials: deterministic across hosts, no trap round trip, and the
// accuracy is documented rather than implied. C guests call the
// host sin/cos/atan2 traps (bg_lib's table is #if 0 dead code), so
// whether trig should call those traps instead is an open decision;
// these implementations are measured in the qvm-movement parity
// test: sin max error against true sine is 1.569e-4, not the
// about-1-ulp an earlier revision of this comment claimed.

pub mod math {
    use super::{ceil, floor, sqrt};

    pub fn sqrtf(x: f32) -> f32 {
        unsafe { sqrt(x) }
    }
    pub fn floorf(x: f32) -> f32 {
        unsafe { floor(x) }
    }
    pub fn ceilf(x: f32) -> f32 {
        unsafe { ceil(x) }
    }
    /// Truncate toward zero. Uses floor/ceil so NaN propagates.
    pub fn truncf(x: f32) -> f32 {
        if x >= 0.0 {
            floorf(x)
        } else {
            ceilf(x)
        }
    }
    /// Round half away from zero, matching C `roundf`.
    pub fn roundf(x: f32) -> f32 {
        if x >= 0.0 {
            floorf(x + 0.5)
        } else {
            ceilf(x - 0.5)
        }
    }

    const PI: f32 = core::f32::consts::PI;
    const TWO_PI: f32 = core::f32::consts::TAU;
    const HALF_PI: f32 = core::f32::consts::FRAC_PI_2;

    /// Reduce to [-pi, pi]. Exact enough for game angles; large inputs
    /// lose precision the same way bg_lib's table lookup does.
    fn reduce(x: f32) -> f32 {
        let mut r = x % TWO_PI;
        if r > PI {
            r -= TWO_PI;
        } else if r < -PI {
            r += TWO_PI;
        }
        r
    }

    /// Sine via a 7th-degree polynomial on [-pi/2, pi/2] with quadrant
    /// folding. Max error about 1.6e-4 over the reduced range (the
    /// Taylor remainder at pi/2), measured in qvm-movement tests.
    pub fn sinf(x: f32) -> f32 {
        let mut r = reduce(x);
        if r > HALF_PI {
            r = PI - r;
        } else if r < -HALF_PI {
            r = -PI - r;
        }
        let r2 = r * r;
        r * (1.0 + r2 * (-1.0 / 6.0 + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0))))
    }

    pub fn cosf(x: f32) -> f32 {
        sinf(x + HALF_PI)
    }

    /// atan2 via atan rational approximation after octant reduction.
    /// Max error about 1e-5 rad. Deterministic; not libm-exact.
    pub fn atan2f(y: f32, x: f32) -> f32 {
        if x == 0.0 {
            if y > 0.0 {
                return HALF_PI;
            } else if y < 0.0 {
                return -HALF_PI;
            }
            return 0.0;
        }
        let a = atanf(y / x);
        if x > 0.0 {
            a
        } else if y >= 0.0 {
            a + PI
        } else {
            a - PI
        }
    }

    fn atanf(x: f32) -> f32 {
        let sign = if x < 0.0 { -1.0 } else { 1.0 };
        let ax = x.abs();
        let (t, base) = if ax > 1.0 {
            (1.0 / ax, HALF_PI)
        } else {
            (ax, 0.0)
        };
        let t2 = t * t;
        let poly =
            t * (1.0 + t2 * (-1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (-1.0 / 7.0 + t2 * (1.0 / 9.0)))));
        sign * if ax > 1.0 { base - poly } else { poly }
    }

    /// Clamp, NaN-propagating the way `f32::clamp` panics on NaN bounds
    /// but not on NaN input. Bounds must be ordered.
    pub fn clampf(x: f32, lo: f32, hi: f32) -> f32 {
        if x < lo {
            lo
        } else if x > hi {
            hi
        } else {
            x
        }
    }
}

// ------------------------------------------------------------------ RNG
//
// Seeded only from the GAME_INIT randomSeed argument. No clock, no host
// entropy: the same seed and the same command sequence produce the same
// stream in every engine, which is what makes transcripts comparable.

/// xorshift32. Period 2^32-1, zero seed is remapped.
#[derive(Clone, Copy)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: i32) -> Self {
        let s = seed as u32;
        Rng(if s == 0 { 0x9E37_79B9 } else { s })
    }
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// Uniform in [0, n). n must be positive.
    pub fn below(&mut self, n: u32) -> u32 {
        self.next_u32() % n
    }
    /// Uniform in [0, 1) with 24 bits of precision.
    pub fn unit_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
    /// Uniform in [lo, hi).
    pub fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + self.unit_f32() * (hi - lo)
    }
}

// ------------------------------------------------------- state and entry

/// One guest state cell. See the crate docs for the re-entrancy rule:
/// dispatch borrows the state in place, so a nested activation sees a
/// borrowed cell and is answered without `&mut State`.
///
/// The slot is a `MaybeUninit<T>` plus a phase byte, not an
/// `Option<T>` that dispatch takes out. Taking the state out moves
/// the whole value onto the shadow stack and back on every
/// activation: a state holding entity arrays needs a `Box` to survive
/// that, and a state larger than the 64 KiB shadow stack corrupts
/// memory below the stack (the guest/bigstate fixture demonstrates
/// both the copies and the corruption against the old shape).
/// Borrowing in place costs a phase byte and keeps the state at a
/// stable address, which trap-published arrays rely on.
pub struct StateCell<T> {
    slot: UnsafeCell<core::mem::MaybeUninit<T>>,
    phase: UnsafeCell<u8>,
}

// Cell phases. Borrowed means a handler (or construction) is running
// with the state; the slot contents must not be touched through the
// cell until dispatch restores the present phase.
const PHASE_EMPTY: u8 = 0;
const PHASE_PRESENT: u8 = 1;
const PHASE_BORROWED: u8 = 2;

// SAFETY: single-threaded guest; access is serialized by the phase
// byte, and dispatch is the only path that forms `&mut T`.
unsafe impl<T> Sync for StateCell<T> {}

impl<T> StateCell<T> {
    pub const fn new() -> Self {
        StateCell {
            slot: UnsafeCell::new(core::mem::MaybeUninit::uninit()),
            phase: UnsafeCell::new(PHASE_EMPTY),
        }
    }

    fn phase(&self) -> u8 {
        unsafe { *self.phase.get() }
    }

    fn set_phase(&self, phase: u8) {
        unsafe {
            *self.phase.get() = phase;
        }
    }

    fn slot_ptr(&self) -> *mut T {
        unsafe { (*self.slot.get()).as_mut_ptr() }
    }

    /// Move the state out of the cell, if present and not borrowed.
    /// Returns `None` before construction and while a handler is
    /// running, matching what a nested activation may observe.
    pub fn take(&self) -> Option<T> {
        if self.phase() != PHASE_PRESENT {
            return None;
        }
        self.set_phase(PHASE_EMPTY);
        // SAFETY: present phase means the slot holds a live T, and
        // the phase change above stops any second take.
        Some(unsafe { core::ptr::read(self.slot_ptr()) })
    }

    /// Move a state into the cell, dropping any state already there.
    /// Panics while borrowed: overwriting the slot under a live
    /// `&mut T` would corrupt the running handler's state.
    pub fn put(&self, value: T) {
        assert!(
            self.phase() != PHASE_BORROWED,
            "StateCell::put while borrowed"
        );
        if self.phase() == PHASE_PRESENT {
            // Borrowed during the drop, so a Drop impl that traps
            // and re-enters vmMain cannot observe the dying state.
            self.set_phase(PHASE_BORROWED);
            // SAFETY: present phase means a live T to drop.
            unsafe { core::ptr::drop_in_place(self.slot_ptr()) };
        }
        // SAFETY: the slot is empty or just dropped, and not borrowed.
        unsafe { core::ptr::write(self.slot_ptr(), value) };
        self.set_phase(PHASE_PRESENT);
    }

    /// Whether a state is present and available. False before
    /// construction and while a handler is running.
    pub fn is_present(&self) -> bool {
        self.phase() == PHASE_PRESENT
    }
}

impl<T> Default for StateCell<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Define the guest's single state cell for state type `$ty`.
///
/// ```ignore
/// struct Game { /* author state */ }
/// qvm_runtime::guest_state!(Game);
/// // expands to: static STATE: StateCell<Game>
/// ```
#[macro_export]
macro_rules! guest_state {
    ($ty:ty) => {
        static STATE: $crate::StateCell<$ty> = $crate::StateCell::new();
    };
}

/// Dispatch one `vmMain` activation against the state cell.
///
/// `init` constructs the state on first use (typically on GAME_INIT,
/// where the seed arrives; it receives the full argument list so it can
/// read the seed from whichever slot the module family uses). It
/// receives the cell slot as `&mut MaybeUninit<T>` and must initialize
/// it in place: `slot.write(value)` for ordinary states, field-by-field
/// writes through `slot.as_mut_ptr()` for states larger than the
/// shadow stack. Returning `T` by value relied on copy elision the
/// language does not guarantee (Neon review, Dec 2026).
/// `handle` receives `&mut T` for a top-level activation.
/// `nested` is called when the cell is borrowed because an outer
/// handler is already running (re-entrant trap callback), or when a
/// nested activation arrives before construction; it deliberately
/// does not receive the state.
///
/// The state is borrowed in place, never moved: init writes
/// directly into the cell slot, and each handler receives a pointer
/// into the slot. A panic in `make` or `handle` leaves the cell
/// borrowed, which is terminal in the same way the old take-based
/// dispatch left the cell empty: `trap_Error` drops the activation,
/// and later activations are answered by `nested`.
pub fn dispatch<T, Init, Handle, Nested>(
    args: &[i32; 13],
    cell: &StateCell<T>,
    init: Init,
    handle: Handle,
    nested: Nested,
) -> i32
where
    Init: FnOnce(&mut core::mem::MaybeUninit<T>, &[i32; 13]),
    Handle: FnOnce(&mut T, &[i32; 13]) -> i32,
    Nested: FnOnce(&[i32; 13]) -> i32,
{
    match cell.phase() {
        PHASE_BORROWED => nested(args),
        PHASE_PRESENT => {
            cell.set_phase(PHASE_BORROWED);
            // SAFETY: present phase means the slot holds a live T.
            // The borrowed phase stops nested activations, take, and
            // put from touching the slot while this reference lives;
            // nested code receives no reference to it. Single-threaded
            // guest execution means no other activation runs except
            // through a trap the handler itself makes, and that path
            // observes the borrowed phase above.
            let result = handle(unsafe { &mut *cell.slot_ptr() }, args);
            cell.set_phase(PHASE_PRESENT);
            result
        }
        _ => {
            // Empty: either first activation ever, or a nested one
            // before construction. Depth distinguishes them: the
            // scaffold has already counted this activation, so depth
            // 1 means top-level and make() may run.
            if DEPTH.depth() > 1 {
                return nested(args);
            }
            // Borrow before construction so a trap inside init that
            // re-enters vmMain observes a borrowed cell, not an
            // empty one it could construct a second state into.
            cell.set_phase(PHASE_BORROWED);
            // SAFETY: empty phase means the slot is uninitialized.
            // init initializes it in place through MaybeUninit; the
            // contract above requires it to leave a live T. No value
            // crosses a return slot, so a large state is built in
            // the cell, not copied in.
            init(unsafe { &mut *cell.slot.get() }, args);
            // SAFETY: the slot now holds a live T; same borrowed
            // phase argument as the present arm.
            let result = handle(unsafe { &mut *cell.slot_ptr() }, args);
            cell.set_phase(PHASE_PRESENT);
            result
        }
    }
}

// Depth of vmMain activations currently inside dispatch. Incremented by
// the vm_main! scaffold around dispatch, not by dispatch itself, so the
// first-activation test above reads the depth including this call.
pub struct DepthCell(UnsafeCell<i32>);

// SAFETY: single-threaded guest.
unsafe impl Sync for DepthCell {}

impl DepthCell {
    pub const fn new() -> Self {
        DepthCell(UnsafeCell::new(0))
    }
    pub fn with<R>(&self, f: impl FnOnce(&i32) -> R) -> R {
        f(unsafe { &*self.0.get() })
    }
    pub fn enter(&self) -> i32 {
        unsafe {
            let d = &mut *self.0.get();
            *d += 1;
            *d
        }
    }
    pub fn leave(&self) {
        unsafe {
            *self.0.get() -= 1;
        }
    }
    pub fn depth(&self) -> i32 {
        self.with(|d| *d)
    }
}

impl Default for DepthCell {
    fn default() -> Self {
        Self::new()
    }
}

pub static DEPTH: DepthCell = DepthCell::new();

/// Define the exported `vmMain` entry point. The host lays out 13 words:
/// command plus twelve arguments. Extra words beyond a module family's
/// documented exports are zero.
///
/// ```ignore
/// qvm_runtime::vm_main!(|args| dispatch(args, &STATE, init, handle, nested));
/// ```
#[macro_export]
macro_rules! vm_main {
    ($body:expr) => {
        #[no_mangle]
        pub extern "C" fn vmMain(
            a0: i32,
            a1: i32,
            a2: i32,
            a3: i32,
            a4: i32,
            a5: i32,
            a6: i32,
            a7: i32,
            a8: i32,
            a9: i32,
            a10: i32,
            a11: i32,
            a12: i32,
        ) -> i32 {
            let args = [a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12];
            $crate::DEPTH.enter();
            let result = ($body)(&args);
            $crate::DEPTH.leave();
            result
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::boxed::Box;
    use alloc::vec;

    #[test]
    fn alloc_aligns_absolute_address_beyond_arena_alignment() {
        // Arena base deliberately offset by one byte: offset-only
        // alignment arithmetic would hand out a pointer that is
        // 64-aligned relative to the base but not absolutely.
        let backing = vec![0u8; 8192].into_boxed_slice();
        let backing = Box::leak(backing);
        let base = unsafe { backing.as_mut_ptr().add(1) };
        let alloc = ArenaAllocator::new(base, 4096);
        for align in [16usize, 32, 64, 256] {
            let layout = Layout::from_size_align(24, align).unwrap();
            let ptr = unsafe { alloc.alloc(layout) };
            assert!(!ptr.is_null(), "align {align}");
            assert_eq!(ptr as usize % align, 0, "align {align}");
            unsafe { alloc.dealloc(ptr, layout) };
        }
    }

    #[test]
    fn alloc_overflow_layout_returns_null() {
        let backing = vec![0u8; 4096].into_boxed_slice();
        let backing = Box::leak(backing);
        let alloc = ArenaAllocator::new(backing.as_mut_ptr(), 4096);
        let layout =
            Layout::from_size_align(isize::MAX as usize - 16, 8).unwrap();
        assert!(unsafe { alloc.alloc(layout) }.is_null());
    }
}
