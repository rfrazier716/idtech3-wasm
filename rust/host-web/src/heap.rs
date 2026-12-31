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

/// Smallest block the heap carves, and the granularity every
/// block extent is rounded to. Keeping extents multiples of 16
/// means an aligned carve never leaves a sliver too small to
/// reuse: prefix waste and suffix remainders are whole blocks
/// or nothing.
const BLOCK_GRANULARITY: usize = 16;
/// Smallest reserve a growth asks the host for. Growth is the
/// expensive step (a `memory.grow` call, and mid-frame once
/// gameplay passes the high-water mark), and a map load climbs
/// from ~18 MB at the menu to ~70 MB in a map, which at exact-need
/// growth is hundreds of calls. 16 MiB keeps that to a handful
/// while the committed-but-unused tail at the menu stays under
/// one chunk. When the host refuses a chunk the heap retries with
/// the exact need, so a nearly full address space still serves
/// what fits.
pub const MIN_GROW_CHUNK: usize = 16 << 20;

/// Free blocks tracked at once. The table lives in the `Heap`
/// value itself, never in heap memory: the native tests run
/// over fake addresses that cannot be dereferenced, and the
/// wasm global allocator cannot allocate its own metadata
/// without recursing. Coalescing on every free keeps the count
/// near the number of live fragmentation gaps. If the table
/// ever fills, a freed block that cannot merge is leaked
/// (never reused) rather than corrupting the list; E1 runs
/// beside the product, and the bound is revisited when the
/// engine composes on this heap.
const MAX_FREE_BLOCKS: usize = 1024;

#[derive(Clone, Copy)]
struct FreeBlock {
    addr: usize,
    size: usize,
}

/// Free-list heap over `[base, end)`. Addresses are plain
/// integers so native tests can run it over a fake buffer
/// without dereferencing wasm pointers. The free list is kept
/// sorted by address so deallocation coalesces with neighbors
/// in one pass.
pub struct Heap<G: Grow> {
    base: usize,
    end: usize,
    grow: G,
    free: [FreeBlock; MAX_FREE_BLOCKS],
    free_count: usize,
    grow_calls: usize,
}

fn align_up(addr: usize, align: usize) -> Option<usize> {
    addr.checked_add(align - 1).map(|sum| sum & !(align - 1))
}

fn round_up(size: usize, granularity: usize) -> Option<usize> {
    align_up(size, granularity)
}

impl<G: Grow> Heap<G> {
    /// Heap over empty memory starting at `base`. Nothing is
    /// usable until the first allocation grows it.
    pub fn new(base: usize, grow: G) -> Self {
        Self {
            base,
            end: base,
            grow,
            free: [FreeBlock { addr: 0, size: 0 }; MAX_FREE_BLOCKS],
            free_count: 0,
            grow_calls: 0,
        }
    }

    /// Allocate `layout`. Returns an address honoring the
    /// layout alignment, or `None` when growth is refused.
    /// Zero-sized layouts return a non-null aligned address
    /// without consuming memory.
    pub fn alloc(&mut self, layout: Layout) -> Option<usize> {
        if layout.size() == 0 {
            // Dangling but aligned and non-null; dealloc of a
            // zero-sized layout is a no-op, so nothing is owed.
            return Some(layout.align());
        }
        let need = round_up(layout.size(), BLOCK_GRANULARITY)?;
        let align = layout.align().max(BLOCK_GRANULARITY);
        // First fit over the address-sorted free list. The
        // prefix before the aligned address and the suffix
        // after the block stay free; both are whole multiples
        // of the granularity, so neither is a sliver.
        for index in 0..self.free_count {
            let block = self.free[index];
            let Some(addr) = align_up(block.addr, align) else {
                continue;
            };
            let Some(block_end) = addr.checked_add(need) else {
                continue;
            };
            if block_end > block.addr + block.size {
                continue;
            }
            self.remove_free(index);
            if addr > block.addr {
                self.insert_free(block.addr, addr - block.addr);
            }
            let suffix = block.addr + block.size - block_end;
            if suffix > 0 {
                self.insert_free(block_end, suffix);
            }
            return Some(addr);
        }
        // No free block fits: grow. The region between the old
        // end and the aligned address, and any excess the grow
        // returned beyond the block, become free blocks.
        let addr = align_up(self.end, align)?;
        let block_end = addr.checked_add(need)?;
        let exact = block_end - self.end;
        // Reserve a chunk beyond the need; fall back to the exact
        // need when the host refuses it (the excess lands on the
        // free list below).
        let new_end = match self.grow.grow(exact.max(MIN_GROW_CHUNK)) {
            Some(end) => end,
            None => self.grow.grow(exact)?,
        };
        self.grow_calls += 1;
        if new_end < block_end {
            return None;
        }
        let old_end = self.end;
        self.end = new_end;
        if addr > old_end {
            self.insert_free(old_end, addr - old_end);
        }
        if new_end > block_end {
            self.insert_free(block_end, new_end - block_end);
        }
        Some(addr)
    }

    /// Return a block from `alloc` with the same layout.
    /// Freed blocks must be reusable, including coalescing
    /// adjacent blocks so a large allocation can reuse two
    /// neighboring freed small ones.
    pub fn dealloc(&mut self, addr: usize, layout: Layout) {
        if layout.size() == 0 {
            return;
        }
        let Some(size) = round_up(layout.size(), BLOCK_GRANULARITY) else {
            return;
        };
        self.insert_free(addr, size);
    }

    /// Insert `[addr, addr + size)` into the sorted free list,
    /// coalescing with adjacent neighbors. A block that cannot
    /// be tracked because the table is full and it merges with
    /// nothing is leaked: correctness holds, reuse is lost.
    fn insert_free(&mut self, addr: usize, size: usize) {
        if size == 0 {
            return;
        }
        let mut addr = addr;
        let mut size = size;
        // First block starting at or after addr.
        let mut index = 0;
        while index < self.free_count && self.free[index].addr < addr {
            index += 1;
        }
        // Merge with the following block when adjacent.
        if index < self.free_count && addr + size == self.free[index].addr {
            size += self.free[index].size;
            self.remove_free(index);
        }
        // Merge with the preceding block when adjacent.
        if index > 0 {
            let prev = self.free[index - 1];
            if prev.addr + prev.size == addr {
                addr = prev.addr;
                size += prev.size;
                self.remove_free(index - 1);
                index -= 1;
            }
        }
        if self.free_count >= MAX_FREE_BLOCKS {
            return;
        }
        // Shift the tail up one slot and insert in order.
        let mut slot = self.free_count;
        while slot > index {
            self.free[slot] = self.free[slot - 1];
            slot -= 1;
        }
        self.free[index] = FreeBlock { addr, size };
        self.free_count += 1;
    }

    fn remove_free(&mut self, index: usize) {
        let mut slot = index;
        while slot + 1 < self.free_count {
            self.free[slot] = self.free[slot + 1];
            slot += 1;
        }
        self.free_count -= 1;
    }

    /// Current heap end. Grows monotonically; never shrinks.
    pub fn end(&self) -> usize {
        self.end
    }

    /// Number of successful growths served to the host so far.
    pub fn grow_calls(&self) -> usize {
        self.grow_calls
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
    fn growth_reserves_a_chunk_beyond_the_need() {
        let mut heap = heap(4 * MIN_GROW_CHUNK);
        let start = heap.end();
        heap.alloc(layout(512, 8)).expect("alloc");
        assert_eq!(heap.end() - start, MIN_GROW_CHUNK);
        // Further small allocations ride the reserve.
        for _ in 0..1000 {
            heap.alloc(layout(512, 8)).expect("alloc");
        }
        assert_eq!(heap.grow_calls(), 1);
    }

    #[test]
    fn growth_larger_than_chunk_gets_at_least_the_need() {
        let mut heap = heap(8 * MIN_GROW_CHUNK);
        let big = 3 * MIN_GROW_CHUNK;
        let addr = heap.alloc(layout(big, 8)).expect("alloc");
        assert!(heap.end() >= addr + big);
    }

    #[test]
    fn refused_chunk_falls_back_to_exact_need() {
        // Capacity far under one chunk: the chunk request is
        // refused, the exact request succeeds.
        let mut heap = heap(4096);
        let start = heap.end();
        heap.alloc(layout(1024, 8)).expect("alloc under chunk");
        assert_eq!(heap.end() - start, 1024);
        assert_eq!(heap.grow_calls(), 1);
    }

    #[test]
    fn refusal_of_chunk_and_need_fails_cleanly() {
        let mut heap = heap(1024);
        let end = heap.end();
        assert!(heap.alloc(layout(2048, 8)).is_none());
        assert_eq!(heap.end(), end);
        assert_eq!(heap.grow_calls(), 0);
        // Heap still serves what fits afterwards.
        assert!(heap.alloc(layout(512, 8)).is_some());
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
        heap.dealloc(addr, layout(0, 64));
    }

    #[test]
    fn split_remainder_serves_smaller_alloc_without_growing() {
        let mut heap = heap(1 << 20);
        let big = heap.alloc(layout(1024, 8)).expect("alloc big");
        let end = heap.end();
        heap.dealloc(big, layout(1024, 8));
        let small = heap.alloc(layout(128, 8)).expect("alloc small");
        assert_eq!(small, big);
        let rest = heap.alloc(layout(896, 8)).expect("alloc rest");
        assert_eq!(rest, big + 128);
        assert_eq!(heap.end(), end, "split reuse must not grow");
    }

    #[test]
    fn churn_reuses_space_and_stays_aligned() {
        let mut heap = heap(1 << 20);
        let mut live: Vec<(usize, Layout)> = Vec::new();
        // Deterministic pseudo-random sizes and alignments,
        // freeing every third block as we go.
        let mut state = 0x2545F491u32;
        for round in 0..512 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let size = ((state >> 16) % 2048 + 1) as usize;
            let align = 1usize << ((state >> 8) % 8);
            let layout = layout(size, align);
            let addr = heap.alloc(layout).expect("churn alloc");
            assert_eq!(addr % align, 0, "round {round} align {align}");
            for &(other, other_layout) in &live {
                assert!(
                    addr + size <= other || other + other_layout.size() <= addr,
                    "overlap round {round}: {addr}+{size} vs {other}+{}",
                    other_layout.size()
                );
            }
            live.push((addr, layout));
            if live.len() > 24 {
                let (addr, layout) = live.remove(0);
                heap.dealloc(addr, layout);
            }
        }
        for (addr, layout) in live {
            heap.dealloc(addr, layout);
        }
        // Everything coalesced back: one block the size of the
        // grown heap fits without growing further.
        let end = heap.end();
        let whole = heap
            .alloc(layout(end - heap.base(), 8))
            .expect("whole heap realloc");
        assert_eq!(whole, heap.base());
        assert_eq!(heap.end(), end);
    }
}
