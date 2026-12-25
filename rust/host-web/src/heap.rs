//! Global allocator for the `wasm32-unknown-unknown` product
//! crate (Emscripten removal E1).
//!
//! Once libc leaves, Rust `alloc` needs a heap the engine owns.
//! The heap is a free-list allocator over wasm linear memory:
//! it starts at a base address the linker leaves free, grows
//! memory through a host-supplied grow function when no free
//! block fits, and never returns memory to the host. Alignment
//! above 8 must work; the binder allocator refused it because C
//! `malloc` only promised 8, and that limitation dies here.
//!
//! The core is target-independent and tested natively against a
//! fake memory. Only the `GlobalAlloc` wiring and the
//! `memory.grow` call are wasm-specific.

use core::alloc::Layout;

/// Grows backing memory by at least `bytes`. Returns the new
/// end address, or `None` when growth is refused. On wasm this
/// wraps `memory.grow`; in tests it extends a fake buffer.
pub trait Grow {
    fn grow(&mut self, bytes: usize) -> Option<usize>;
}

/// Free-list heap over `[base, end)`. Addresses are plain
/// integers so native tests can run it over a fake buffer
/// without dereferencing wasm pointers.
pub struct Heap<G: Grow> {
    base: usize,
    end: usize,
    grow: G,
    // Executor fill: free-list state. Block headers, splitting,
    // and coalescing are implementation; the contract is the
    // methods below and their tests.
    _private: (),
}

impl<G: Grow> Heap<G> {
    /// Heap over empty memory starting at `base`. Nothing is
    /// usable until the first allocation grows it.
    pub fn new(base: usize, grow: G) -> Self {
        Self {
            base,
            end: base,
            grow,
            _private: (),
        }
    }

    /// Allocate `layout`. Returns an address honoring the
    /// layout alignment, or `None` when growth is refused.
    /// Zero-sized layouts return a non-null aligned address
    /// without consuming memory.
    pub fn alloc(&mut self, layout: Layout) -> Option<usize> {
        let _ = layout;
        unimplemented!("E1 executor fill: free-list alloc")
    }

    /// Return a block from `alloc` with the same layout.
    /// Freed blocks must be reusable, including coalescing
    /// adjacent blocks so a large allocation can reuse two
    /// neighboring freed small ones.
    pub fn dealloc(&mut self, addr: usize, layout: Layout) {
        let _ = (addr, layout);
        unimplemented!("E1 executor fill: free-list dealloc")
    }

    /// Current heap end. Grows monotonically; never shrinks.
    pub fn end(&self) -> usize {
        self.end
    }

    pub fn base(&self) -> usize {
        self.base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    struct FakeMemory {
        capacity: usize,
        end: usize,
        grows: usize,
    }

    impl Grow for FakeMemory {
        fn grow(&mut self, bytes: usize) -> Option<usize> {
            let want = self.end.checked_add(bytes)?;
            if want > self.capacity {
                return None;
            }
            self.end = want;
            self.grows += 1;
            Some(self.end)
        }
    }

    fn heap(capacity: usize) -> Heap<FakeMemory> {
        Heap::new(
            0x10000,
            FakeMemory {
                capacity: 0x10000 + capacity,
                end: 0x10000,
                grows: 0,
            },
        )
    }

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn alloc_honors_alignment_above_eight() {
        let mut heap = heap(1 << 20);
        for align in [16usize, 32, 64, 256] {
            let addr = heap.alloc(layout(24, align)).expect("alloc");
            assert_eq!(addr % align, 0, "align {align}");
        }
    }

    #[test]
    fn alloc_blocks_do_not_overlap() {
        let mut heap = heap(1 << 20);
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        for size in [1usize, 7, 64, 1000, 33, 4096] {
            let addr = heap.alloc(layout(size, 8)).expect("alloc");
            for &(other, other_size) in &blocks {
                assert!(
                    addr + size <= other || other + other_size <= addr,
                    "overlap: {addr}+{size} vs {other}+{other_size}"
                );
            }
            blocks.push((addr, size));
        }
    }

    #[test]
    fn freed_block_is_reused_without_growing() {
        let mut heap = heap(1 << 20);
        let first = heap.alloc(layout(512, 8)).expect("alloc");
        let end_after_first = heap.end();
        heap.dealloc(first, layout(512, 8));
        let second = heap.alloc(layout(512, 8)).expect("realloc");
        assert_eq!(second, first);
        assert_eq!(heap.end(), end_after_first, "reuse must not grow");
    }

    #[test]
    fn adjacent_freed_blocks_coalesce() {
        let mut heap = heap(1 << 20);
        let a = heap.alloc(layout(256, 8)).expect("alloc a");
        let b = heap.alloc(layout(256, 8)).expect("alloc b");
        let end = heap.end();
        heap.dealloc(a, layout(256, 8));
        heap.dealloc(b, layout(256, 8));
        let big = heap.alloc(layout(512, 8)).expect("alloc big");
        assert_eq!(heap.end(), end, "coalesced reuse must not grow");
        assert!(big == a || big == b, "big block reuses freed space");
    }

    #[test]
    fn growth_refusal_returns_none() {
        let mut heap = heap(1024);
        assert!(heap.alloc(layout(512, 8)).is_some());
        assert!(heap.alloc(layout(1 << 20, 8)).is_none());
    }

    #[test]
    fn zero_sized_alloc_is_aligned_and_free() {
        let mut heap = heap(1024);
        let addr = heap.alloc(layout(0, 64)).expect("zst alloc");
        assert_eq!(addr % 64, 0);
        assert_ne!(addr, 0);
    }
}
