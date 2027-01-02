//! Global allocator for the `wasm32-unknown-unknown` product
//! crate (Emscripten removal E1).
//!
//! Once libc leaves, Rust `alloc` needs a heap the engine owns.
//! The heap is a two-level segregated fit (TLSF) allocator with
//! in-band boundary tags over wasm linear memory: it starts at a
//! base address the linker leaves free, grows memory through a
//! host-supplied grow function when no free block fits, and never
//! returns memory to the host. Alignment above 8 must work; the
//! binder allocator refused it because C `malloc` only promised 8,
//! and that limitation dies here.
//!
//! Every `alloc`, `dealloc`, and in-place `realloc` is O(1) with
//! immediate physical neighbor coalescing and no cap on tracked
//! free blocks, so long-lived fragmentation cannot degrade frame
//! time or leak freed ranges.
//!
//! The core is target-independent and tested natively against a
//! `Vec<u8>`-backed test memory. Only the `GlobalAlloc` wiring
//! and the `memory.grow` call are wasm-specific.

use core::alloc::Layout;
use core::ptr;

/// Grows backing memory by at least `bytes`. Returns the new
/// end address, or `None` when growth is refused. On wasm this
/// wraps `memory.grow`; in tests it extends a fake buffer.
pub trait Grow {
    fn grow(&mut self, bytes: usize) -> Option<usize>;
}

/// Minimum alignment and block-size granularity. Every block
/// header and every returned user pointer sits on a 16-byte
/// boundary, so alignment <= 16 needs zero padding and every
/// prefix/suffix split is a multiple of 16.
const ALIGN: usize = 16;

/// Size of `BlockHeader` (16 bytes on both 32-bit and 64-bit).
const HEADER_SIZE: usize = core::mem::size_of::<BlockHeader>();

/// Smallest valid block (16-byte header + 16-byte minimum payload
/// for the doubly-linked free list pointers).
const MIN_BLOCK_SIZE: usize = 32;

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

/// Bit flags stored in the low 4 bits of `BlockHeader::size_and_flags`
/// (always zero in a 16-byte-aligned block size).
const FLAG_FREE: usize = 1 << 0;
const FLAG_PREV_FREE: usize = 1 << 1;
const FLAG_LAST: usize = 1 << 2;
const SIZE_MASK: usize = !(ALIGN - 1);

/// TLSF two-level segregation parameters:
/// - `fl = 0` holds exact 16-byte classes for sizes `32..128` (`sl = 0..6`).
/// - `fl = 1..FL_COUNT` divides each power of two `[2^(fl+6), 2^(fl+7))`
///   into `SL_COUNT = 8` linear sub-classes.
///
/// `FL_COUNT = 28` covers up to `2^34` bytes on 64-bit and the entire
/// 4 GiB address space on wasm32.
const FL_COUNT: usize = 28;
const SL_SHIFT: usize = 3;
const SL_COUNT: usize = 1 << SL_SHIFT;

/// Per-block header placed immediately before the block's payload.
/// `size_of::<BlockHeader>() == 16` on both 32-bit and 64-bit targets.
#[repr(C, align(16))]
struct BlockHeader {
    size_and_flags: usize,
    prev_phys: *mut BlockHeader,
}

/// Intrusive doubly-linked free list pointers stored in the payload
/// of a free block (at `header + HEADER_SIZE`).
#[repr(C)]
struct FreeLinks {
    prev_free: *mut BlockHeader,
    next_free: *mut BlockHeader,
}

const _: () = {
    assert!(core::mem::size_of::<BlockHeader>() == 16);
    assert!(core::mem::align_of::<BlockHeader>() == ALIGN);
    assert!(core::mem::size_of::<FreeLinks>() <= MIN_BLOCK_SIZE - HEADER_SIZE);
};

impl BlockHeader {
    #[inline]
    fn size(&self) -> usize {
        self.size_and_flags & SIZE_MASK
    }

    #[inline]
    fn set_size(&mut self, size: usize) {
        debug_assert!(size >= MIN_BLOCK_SIZE && size.is_multiple_of(ALIGN));
        self.size_and_flags = (self.size_and_flags & !SIZE_MASK) | size;
    }

    #[inline]
    fn is_free(&self) -> bool {
        self.size_and_flags & FLAG_FREE != 0
    }

    #[inline]
    fn set_free(&mut self, free: bool) {
        if free {
            self.size_and_flags |= FLAG_FREE;
        } else {
            self.size_and_flags &= !FLAG_FREE;
        }
    }

    #[inline]
    fn is_prev_free(&self) -> bool {
        self.size_and_flags & FLAG_PREV_FREE != 0
    }

    #[inline]
    fn set_prev_free(&mut self, prev_free: bool) {
        if prev_free {
            self.size_and_flags |= FLAG_PREV_FREE;
        } else {
            self.size_and_flags &= !FLAG_PREV_FREE;
        }
    }

    #[inline]
    fn is_last(&self) -> bool {
        self.size_and_flags & FLAG_LAST != 0
    }

    #[inline]
    fn set_last(&mut self, last: bool) {
        if last {
            self.size_and_flags |= FLAG_LAST;
        } else {
            self.size_and_flags &= !FLAG_LAST;
        }
    }

    /// # Safety
    /// `block` must point to a valid `BlockHeader` whose `is_last()` is false.
    #[inline]
    unsafe fn next_phys(block: *mut BlockHeader) -> *mut BlockHeader {
        // SAFETY: caller guarantees this is not the last block, so the
        // next block starts immediately after `size()` bytes.
        unsafe { (block as *mut u8).add((*block).size()) as *mut BlockHeader }
    }

    /// # Safety
    /// `block` must point to a valid free `BlockHeader`.
    #[inline]
    unsafe fn links(block: *mut BlockHeader) -> *mut FreeLinks {
        // SAFETY: every block is at least `MIN_BLOCK_SIZE = 32` bytes and
        // `FreeLinks` fits in the payload starting at `HEADER_SIZE = 16`.
        unsafe { (block as *mut u8).add(HEADER_SIZE) as *mut FreeLinks }
    }
}

/// TLSF heap over `[base, end)`. Free blocks are linked in-band inside
/// linear memory and indexed by two-level bitmaps for O(1) allocation,
/// deallocation, and immediate coalescing.
pub struct Heap<G: Grow> {
    base: usize,
    end: usize,
    grow: G,
    last_block: *mut BlockHeader,
    fl_bitmap: u32,
    sl_bitmap: [u8; FL_COUNT],
    heads: [[*mut BlockHeader; SL_COUNT]; FL_COUNT],
    grow_calls: usize,
}

#[inline]
fn align_up(addr: usize, align: usize) -> Option<usize> {
    addr.checked_add(align - 1).map(|sum| sum & !(align - 1))
}

#[inline]
fn round_up(size: usize, granularity: usize) -> Option<usize> {
    align_up(size, granularity)
}

/// Map a free block's total `size` (>= `MIN_BLOCK_SIZE`) to its TLSF
/// `(fl, sl)` bucket.
#[inline]
fn mapping_insert(size: usize) -> (usize, usize) {
    debug_assert!(size >= MIN_BLOCK_SIZE);
    if size < 128 {
        (0, (size - MIN_BLOCK_SIZE) / ALIGN)
    } else {
        let msb = (usize::BITS - 1 - size.leading_zeros()) as usize;
        let fl = msb - 6;
        if fl < FL_COUNT {
            let sl = (size >> (msb - SL_SHIFT)) & (SL_COUNT - 1);
            (fl, sl)
        } else {
            (FL_COUNT - 1, SL_COUNT - 1)
        }
    }
}

/// Map a required allocation `size` (>= `MIN_BLOCK_SIZE`) to the smallest
/// TLSF `(fl, sl)` bucket where every block is guaranteed `>= size`.
#[inline]
fn mapping_search(size: usize) -> Option<(usize, usize)> {
    debug_assert!(size >= MIN_BLOCK_SIZE);
    if size < 128 {
        Some((0, (size - MIN_BLOCK_SIZE) / ALIGN))
    } else {
        let msb = (usize::BITS - 1 - size.leading_zeros()) as usize;
        let round = (1usize << (msb - SL_SHIFT)) - 1;
        let rounded = size.checked_add(round)? & !round;
        Some(mapping_insert(rounded))
    }
}

/// Compute the total block size (header + rounded payload) needed for
/// `size` bytes, at least `MIN_BLOCK_SIZE`.
#[inline]
fn block_need(size: usize) -> Option<usize> {
    let payload = round_up(size.max(ALIGN), ALIGN)?;
    payload.checked_add(HEADER_SIZE)
}

/// Compute the aligned user pointer inside `[block_addr, block_addr + block_size)`
/// such that the prefix before the aligned block's header is either `0` or
/// `>= MIN_BLOCK_SIZE` (valid free block). Returns `(aligned_block_addr, user_addr)`
/// if it fits.
#[inline]
fn fit_aligned(
    block_addr: usize,
    block_size: usize,
    need: usize,
    align: usize,
) -> Option<(usize, usize)> {
    let block_end = block_addr.checked_add(block_size)?;
    if align <= ALIGN {
        if block_size >= need {
            return Some((block_addr, block_addr + HEADER_SIZE));
        }
        return None;
    }
    let min_user = block_addr.checked_add(HEADER_SIZE)?;
    let mut user = align_up(min_user, align)?;
    let mut aligned_block = user - HEADER_SIZE;
    let prefix = aligned_block - block_addr;
    if prefix > 0 && prefix < MIN_BLOCK_SIZE {
        // A 16-byte prefix cannot hold a free block header+links;
        // step forward by one alignment stride (`align >= 32`).
        user = user.checked_add(align)?;
        aligned_block = user - HEADER_SIZE;
    }
    if aligned_block.checked_add(need)? <= block_end {
        Some((aligned_block, user))
    } else {
        None
    }
}

impl<G: Grow> Heap<G> {
    /// Heap over empty memory starting at `base`. Nothing is
    /// usable until the first allocation grows it.
    pub fn new(base: usize, grow: G) -> Self {
        Self {
            base,
            end: base,
            grow,
            last_block: ptr::null_mut(),
            fl_bitmap: 0,
            sl_bitmap: [0; FL_COUNT],
            heads: [[ptr::null_mut(); SL_COUNT]; FL_COUNT],
            grow_calls: 0,
        }
    }

    /// Push `block` onto the head of its TLSF free list.
    ///
    /// # Safety
    /// `block` must point to a valid, currently unlinked free `BlockHeader`.
    unsafe fn link_free(&mut self, block: *mut BlockHeader) {
        let size = unsafe { (*block).size() };
        let (fl, sl) = mapping_insert(size);
        let head = self.heads[fl][sl];
        let links = unsafe { BlockHeader::links(block) };
        unsafe {
            (*links).prev_free = ptr::null_mut();
            (*links).next_free = head;
            if !head.is_null() {
                (*BlockHeader::links(head)).prev_free = block;
            }
        }
        self.heads[fl][sl] = block;
        self.sl_bitmap[fl] |= 1u8 << sl;
        self.fl_bitmap |= 1u32 << fl;
    }

    /// Unlink `block` from its TLSF free list.
    ///
    /// # Safety
    /// `block` must currently be linked in its TLSF free list.
    unsafe fn unlink_free(&mut self, block: *mut BlockHeader) {
        let size = unsafe { (*block).size() };
        let (fl, sl) = mapping_insert(size);
        let links = unsafe { BlockHeader::links(block) };
        let prev = unsafe { (*links).prev_free };
        let next = unsafe { (*links).next_free };
        if !prev.is_null() {
            unsafe { (*BlockHeader::links(prev)).next_free = next };
        } else {
            self.heads[fl][sl] = next;
        }
        if !next.is_null() {
            unsafe { (*BlockHeader::links(next)).prev_free = prev };
        }
        if self.heads[fl][sl].is_null() {
            self.sl_bitmap[fl] &= !(1u8 << sl);
            if self.sl_bitmap[fl] == 0 {
                self.fl_bitmap &= !(1u32 << fl);
            }
        }
    }

    /// Find a free block whose size is at least `size` in O(1).
    /// Checks the head of the block's exact `mapping_insert` bucket
    /// first for O(1) LIFO reuse of recently freed same-size blocks,
    /// then falls back to `mapping_search` over strictly larger
    /// buckets whose every entry is guaranteed `>= size`.
    fn find_suitable(&self, size: usize) -> *mut BlockHeader {
        let (ins_fl, ins_sl) = mapping_insert(size);
        let head = self.heads[ins_fl][ins_sl];
        if !head.is_null() && unsafe { (*head).size() >= size } {
            return head;
        }
        let Some((fl, sl)) = mapping_search(size) else {
            return ptr::null_mut();
        };
        let sl_map = self.sl_bitmap[fl] & (!0u8 << sl);
        if sl_map != 0 {
            let found_sl = sl_map.trailing_zeros() as usize;
            return self.heads[fl][found_sl];
        }
        if fl + 1 >= FL_COUNT {
            return ptr::null_mut();
        }
        let fl_map = self.fl_bitmap & (!0u32 << (fl + 1));
        if fl_map == 0 {
            return ptr::null_mut();
        }
        let found_fl = fl_map.trailing_zeros() as usize;
        let found_sl = self.sl_bitmap[found_fl].trailing_zeros() as usize;
        self.heads[found_fl][found_sl]
    }

    /// Split off the tail of `block` beyond `keep_size` if it is at least
    /// `MIN_BLOCK_SIZE`, linking the remainder (coalesced with any free next
    /// physical block) into the TLSF free lists.
    ///
    /// # Safety
    /// `block` must be a valid, currently unlinked allocated block whose
    /// `size() >= keep_size` (`keep_size >= MIN_BLOCK_SIZE`, multiple of 16).
    unsafe fn trim_tail(&mut self, block: *mut BlockHeader, keep_size: usize) {
        let total = unsafe { (*block).size() };
        let suffix = total - keep_size;
        if suffix < MIN_BLOCK_SIZE {
            return;
        }
        let was_last = unsafe { (*block).is_last() };
        unsafe {
            (*block).set_size(keep_size);
            (*block).set_last(false);
        }
        let tail = unsafe { (block as *mut u8).add(keep_size) as *mut BlockHeader };
        let mut tail_size = suffix;
        let mut tail_last = was_last;
        if !was_last {
            let next = unsafe { (block as *mut u8).add(total) as *mut BlockHeader };
            if unsafe { (*next).is_free() } {
                unsafe { self.unlink_free(next) };
                tail_size += unsafe { (*next).size() };
                tail_last = unsafe { (*next).is_last() };
            }
        }
        unsafe {
            ptr::write(
                tail,
                BlockHeader {
                    size_and_flags: tail_size | FLAG_FREE | if tail_last { FLAG_LAST } else { 0 },
                    prev_phys: block,
                },
            );
            if tail_last {
                self.last_block = tail;
            } else {
                let after = BlockHeader::next_phys(tail);
                (*after).prev_phys = tail;
                (*after).set_prev_free(true);
            }
            self.link_free(tail);
        }
    }

    /// Carve an allocation of `(need, align)` out of the unlinked free
    /// `block`, returning any prefix and suffix back to the free lists.
    ///
    /// # Safety
    /// `block` must be a valid unlinked free block large enough for
    /// `fit_aligned(block, block.size(), need, align)` to succeed.
    unsafe fn carve_block(&mut self, block: *mut BlockHeader, need: usize, align: usize) -> usize {
        let block_addr = block as usize;
        let block_size = unsafe { (*block).size() };
        let was_last = unsafe { (*block).is_last() };
        let (aligned_addr, user_addr) =
            fit_aligned(block_addr, block_size, need, align).expect("pre-checked fit");

        let alloc_block = if aligned_addr > block_addr {
            let prefix = aligned_addr - block_addr;
            let rem_size = block_size - prefix;
            // Keep `[block_addr, aligned_addr)` as a free prefix block.
            unsafe {
                (*block).set_size(prefix);
                (*block).set_free(true);
                (*block).set_last(false);
                self.link_free(block);
            }
            let aligned = aligned_addr as *mut BlockHeader;
            unsafe {
                ptr::write(
                    aligned,
                    BlockHeader {
                        size_and_flags: rem_size
                            | FLAG_PREV_FREE
                            | if was_last { FLAG_LAST } else { 0 },
                        prev_phys: block,
                    },
                );
                if was_last {
                    self.last_block = aligned;
                } else {
                    let after = BlockHeader::next_phys(aligned);
                    (*after).prev_phys = aligned;
                    (*after).set_prev_free(false);
                }
            }
            aligned
        } else {
            unsafe {
                (*block).set_free(false);
                if !was_last {
                    let after = BlockHeader::next_phys(block);
                    (*after).set_prev_free(false);
                }
            }
            block
        };

        unsafe { self.trim_tail(alloc_block, need) };
        user_addr
    }

    /// Grow backing memory to fit `(need, align)`, linking the newly
    /// available region as a free block (coalesced into `last_block`
    /// when `last_block` is free and contiguous).
    fn grow_for(&mut self, need: usize, align: usize) -> Option<*mut BlockHeader> {
        // Determine the starting address of the block that will absorb
        // the grown space: either an existing contiguous free `last_block`
        // or the next 16-byte-aligned address at/after `self.end`.
        let tail_free = !self.last_block.is_null() && unsafe { (*self.last_block).is_free() };
        let region_start = if tail_free {
            let last_end = self.last_block as usize + unsafe { (*self.last_block).size() };
            if last_end == self.end {
                self.last_block as usize
            } else {
                align_up(self.end, ALIGN)?
            }
        } else {
            align_up(self.end, ALIGN)?
        };

        // Exact end address required so `fit_aligned(region_start, ...)`
        // succeeds for `(need, align)`.
        let min_user = region_start.checked_add(HEADER_SIZE)?;
        let mut user = align_up(min_user, align.max(ALIGN))?;
        let mut aligned_block = user - HEADER_SIZE;
        let prefix = aligned_block - region_start;
        if prefix > 0 && prefix < MIN_BLOCK_SIZE {
            user = user.checked_add(align.max(ALIGN))?;
            aligned_block = user - HEADER_SIZE;
        }
        let target_end = aligned_block.checked_add(need)?;
        let exact = target_end.saturating_sub(self.end).max(MIN_BLOCK_SIZE);

        let new_end = match self.grow.grow(exact.max(MIN_GROW_CHUNK)) {
            Some(end) => end,
            None => self.grow.grow(exact)?,
        };
        let aligned_new_end = new_end & !(ALIGN - 1);
        if aligned_new_end < target_end {
            return None;
        }
        self.grow_calls += 1;
        let old_end = self.end;
        self.end = new_end;

        // Coalesce with contiguous free `last_block` if possible.
        if tail_free {
            let last = self.last_block;
            let last_addr = last as usize;
            let last_size = unsafe { (*last).size() };
            if last_addr + last_size == old_end {
                unsafe {
                    self.unlink_free(last);
                    (*last).set_size(aligned_new_end - last_addr);
                }
                return Some(last);
            }
        }

        let start = align_up(old_end, ALIGN)?;
        let size = aligned_new_end - start;
        if size < MIN_BLOCK_SIZE {
            return None;
        }
        let prev = self.last_block;
        let contiguous = !prev.is_null() && (prev as usize + unsafe { (*prev).size() } == start);
        let prev_phys = if contiguous { prev } else { ptr::null_mut() };
        let prev_free = contiguous && unsafe { (*prev).is_free() };
        if contiguous {
            unsafe { (*prev).set_last(false) };
        }
        let fresh = start as *mut BlockHeader;
        unsafe {
            ptr::write(
                fresh,
                BlockHeader {
                    size_and_flags: size
                        | FLAG_FREE
                        | FLAG_LAST
                        | if prev_free { FLAG_PREV_FREE } else { 0 },
                    prev_phys,
                },
            );
        }
        self.last_block = fresh;
        Some(fresh)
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
        let need = block_need(layout.size())?;
        let align = layout.align().max(ALIGN);

        // For align <= 16 any block >= need fits with zero padding.
        // For align > 16, searching for `need + align + MIN_BLOCK_SIZE`
        // guarantees the first block found in O(1) fits after padding.
        let search_size = if align <= ALIGN {
            need
        } else {
            need.checked_add(align)?.checked_add(MIN_BLOCK_SIZE)?
        };
        let mut block = self.find_suitable(search_size);

        // Tight-space fallback for over-aligned requests: check the
        // head of the exact `need` bucket before asking the host to grow.
        if block.is_null() && align > ALIGN {
            let candidate = self.find_suitable(need);
            if !candidate.is_null()
                && fit_aligned(
                    candidate as usize,
                    unsafe { (*candidate).size() },
                    need,
                    align,
                )
                .is_some()
            {
                block = candidate;
            }
        }

        if !block.is_null() {
            unsafe { self.unlink_free(block) };
            return Some(unsafe { self.carve_block(block, need, align) });
        }

        // No free block fits: grow backing memory and carve directly.
        let grown = self.grow_for(need, align)?;
        Some(unsafe { self.carve_block(grown, need, align) })
    }

    /// Return a block from `alloc` with the same layout.
    /// Freed blocks coalesce immediately with physical neighbors
    /// in O(1).
    pub fn dealloc(&mut self, addr: usize, layout: Layout) {
        if layout.size() == 0 {
            return;
        }
        let mut block = (addr - HEADER_SIZE) as *mut BlockHeader;
        unsafe {
            // Coalesce with the next physical block if free.
            if !(*block).is_last() {
                let next = BlockHeader::next_phys(block);
                if (*next).is_free() {
                    self.unlink_free(next);
                    let merged = (*block).size() + (*next).size();
                    (*block).set_size(merged);
                    if (*next).is_last() {
                        (*block).set_last(true);
                        self.last_block = block;
                    } else {
                        let after = BlockHeader::next_phys(next);
                        (*after).prev_phys = block;
                    }
                }
            }
            // Coalesce with the preceding physical block if free.
            if (*block).is_prev_free() {
                let prev = (*block).prev_phys;
                self.unlink_free(prev);
                let merged = (*prev).size() + (*block).size();
                (*prev).set_size(merged);
                if (*block).is_last() {
                    (*prev).set_last(true);
                    self.last_block = prev;
                } else {
                    let after = BlockHeader::next_phys(block);
                    (*after).prev_phys = prev;
                }
                block = prev;
            }
            (*block).set_free(true);
            if !(*block).is_last() {
                let after = BlockHeader::next_phys(block);
                (*after).set_prev_free(true);
            }
            self.link_free(block);
        }
    }

    /// Resize a live allocation in-place when it shrinks or when the
    /// physically next block is free and large enough; otherwise fall
    /// back to alloc + copy + dealloc.
    pub fn realloc(&mut self, addr: usize, old_layout: Layout, new_size: usize) -> Option<usize> {
        if old_layout.size() == 0 {
            return self.alloc(Layout::from_size_align(new_size, old_layout.align()).ok()?);
        }
        if new_size == 0 {
            self.dealloc(addr, old_layout);
            return Some(old_layout.align());
        }
        let need = block_need(new_size)?;
        let block = (addr - HEADER_SIZE) as *mut BlockHeader;
        let cur_size = unsafe { (*block).size() };

        // Shrink or same size: trim excess tail in-place.
        if need <= cur_size {
            unsafe { self.trim_tail(block, need) };
            return Some(addr);
        }

        // Grow in-place into an adjacent free next block if large enough.
        if unsafe { !(*block).is_last() } {
            let next = unsafe { BlockHeader::next_phys(block) };
            if unsafe { (*next).is_free() } {
                let combined = cur_size + unsafe { (*next).size() };
                if combined >= need {
                    unsafe {
                        self.unlink_free(next);
                        (*block).set_size(combined);
                        if (*next).is_last() {
                            (*block).set_last(true);
                            self.last_block = block;
                        } else {
                            let after = BlockHeader::next_phys(next);
                            (*after).prev_phys = block;
                            (*after).set_prev_free(false);
                        }
                        self.trim_tail(block, need);
                    }
                    return Some(addr);
                }
            }
        }

        // Fallback: allocate a fresh block, copy, and release the old one.
        let new_layout = Layout::from_size_align(new_size, old_layout.align()).ok()?;
        let new_addr = self.alloc(new_layout)?;
        let copy_len = old_layout.size().min(new_size);
        unsafe {
            ptr::copy_nonoverlapping(addr as *const u8, new_addr as *mut u8, copy_len);
        }
        self.dealloc(addr, old_layout);
        Some(new_addr)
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
    use alloc::boxed::Box;
    use alloc::vec;
    use alloc::vec::Vec;

    /// Backing buffer for native tests. Keeps a real allocation so
    /// in-band headers and free links dereference real memory.
    struct FakeMemory {
        _buf: Box<[u8]>,
        capacity: usize,
        end: usize,
        grows: usize,
    }

    impl FakeMemory {
        fn new(capacity: usize) -> (usize, Self) {
            // Add ALIGN slack so `start` can be 16-byte aligned.
            let buf = vec![0u8; capacity + ALIGN].into_boxed_slice();
            let raw = buf.as_ptr() as usize;
            let start = align_up(raw, ALIGN).unwrap();
            (
                start,
                Self {
                    _buf: buf,
                    capacity: start + capacity,
                    end: start,
                    grows: 0,
                },
            )
        }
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
        let (base, mem) = FakeMemory::new(capacity);
        Heap::new(base, mem)
    }

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    /// Walk every physical block and every TLSF bucket to verify
    /// structural invariants: no adjacent free blocks, exact bitmap
    /// consistency, and full coverage of `[base, end)`.
    fn assert_invariants(h: &Heap<FakeMemory>) {
        let mut phys_free = 0usize;
        if !h.last_block.is_null() {
            let mut cur = align_up(h.base, ALIGN).unwrap() as *mut BlockHeader;
            let mut prev = ptr::null_mut();
            let mut prev_was_free = false;
            loop {
                unsafe {
                    let size = (*cur).size();
                    assert!(size >= MIN_BLOCK_SIZE && size.is_multiple_of(ALIGN));
                    assert_eq!((*cur).prev_phys, prev);
                    assert_eq!((*cur).is_prev_free(), prev_was_free);
                    let free = (*cur).is_free();
                    assert!(!(free && prev_was_free), "uncoalesced adjacent free blocks");
                    if free {
                        phys_free += 1;
                    }
                    prev = cur;
                    prev_was_free = free;
                    if (*cur).is_last() {
                        assert_eq!(cur, h.last_block);
                        assert_eq!(cur as usize + size, h.end & !(ALIGN - 1));
                        break;
                    }
                    cur = BlockHeader::next_phys(cur);
                }
            }
        }
        let mut list_free = 0usize;
        for fl in 0..FL_COUNT {
            let fl_bit = (h.fl_bitmap >> fl) & 1 != 0;
            assert_eq!(fl_bit, h.sl_bitmap[fl] != 0);
            for sl in 0..SL_COUNT {
                let sl_bit = (h.sl_bitmap[fl] >> sl) & 1 != 0;
                let mut cur = h.heads[fl][sl];
                assert_eq!(sl_bit, !cur.is_null());
                let mut prev = ptr::null_mut();
                while !cur.is_null() {
                    unsafe {
                        assert!((*cur).is_free());
                        assert_eq!(mapping_insert((*cur).size()), (fl, sl));
                        let links = BlockHeader::links(cur);
                        assert_eq!((*links).prev_free, prev);
                        prev = cur;
                        cur = (*links).next_free;
                    }
                    list_free += 1;
                }
            }
        }
        assert_eq!(phys_free, list_free, "physical vs linked free block count");
    }

    #[test]
    fn alloc_honors_alignment_above_eight() {
        let mut heap = heap(1 << 20);
        for align in [16usize, 32, 64, 256, 4096] {
            let addr = heap.alloc(layout(24, align)).expect("alloc");
            assert_eq!(addr % align, 0, "align {align}");
            assert_invariants(&heap);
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
        assert_invariants(&heap);
    }

    #[test]
    fn freed_block_is_reused_without_growing() {
        let mut heap = heap(1 << 20);
        let first = heap.alloc(layout(512, 8)).expect("alloc");
        let end_after_first = heap.end();
        heap.dealloc(first, layout(512, 8));
        assert_invariants(&heap);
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
        assert_invariants(&heap);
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
        assert_eq!(heap.end() - start, 1024 + HEADER_SIZE);
        assert_eq!(heap.grow_calls(), 1);
        assert_invariants(&heap);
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
        assert_invariants(&heap);
    }

    #[test]
    fn growth_refusal_returns_none() {
        let mut heap = heap(1024);
        assert!(heap.alloc(layout(512, 8)).is_some());
        assert!(heap.alloc(layout(1 << 20, 8)).is_none());
        assert_invariants(&heap);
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
        let rest = heap.alloc(layout(880, 8)).expect("alloc rest");
        assert_eq!(rest, big + 128 + HEADER_SIZE);
        assert_eq!(heap.end(), end, "split reuse must not grow");
        assert_invariants(&heap);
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
        assert_invariants(&heap);
        for (addr, layout) in live {
            heap.dealloc(addr, layout);
        }
        assert_invariants(&heap);
        // Everything coalesced back: one block covering the grown
        // heap (minus its single 16-byte header) fits without growing.
        let end = heap.end();
        let whole = heap
            .alloc(layout(end - heap.base() - HEADER_SIZE, 8))
            .expect("whole heap realloc");
        assert_eq!(whole, heap.base() + HEADER_SIZE);
        assert_eq!(heap.end(), end);
    }

    #[test]
    fn heavy_fragmentation_beyond_old_1024_cap_does_not_leak() {
        // Allocate 6000 alternating blocks and free every other one
        // (3000 non-adjacent free holes, far past the old 1024-entry
        // free-table cap), then reallocate and release all of them.
        // Zero bytes may leak and every block must coalesce back.
        let mut heap = heap(2 << 20);
        let mut live = Vec::with_capacity(6000);
        let l = layout(48, 16);
        for _ in 0..6000 {
            live.push(heap.alloc(l).expect("alloc"));
        }
        let peak_end = heap.end();
        let mut kept = Vec::with_capacity(3000);
        for (i, addr) in live.into_iter().enumerate() {
            if i % 2 == 0 {
                heap.dealloc(addr, l);
            } else {
                kept.push(addr);
            }
        }
        assert_invariants(&heap);
        // Reallocating 3000 blocks must reuse the 3000 holes without growing.
        for _ in 0..3000 {
            kept.push(heap.alloc(l).expect("reuse hole"));
        }
        assert_eq!(heap.end(), peak_end, "must reuse all 3000 holes");
        for addr in kept {
            heap.dealloc(addr, l);
        }
        assert_invariants(&heap);
        let whole = heap
            .alloc(layout(peak_end - heap.base() - HEADER_SIZE, 16))
            .expect("full coalesce");
        assert_eq!(whole, heap.base() + HEADER_SIZE);
        assert_eq!(heap.end(), peak_end);
    }

    #[test]
    fn realloc_grows_in_place_and_preserves_bytes() {
        let mut heap = heap(1 << 20);
        let a = heap.alloc(layout(64, 16)).expect("a");
        let b = heap.alloc(layout(256, 16)).expect("b");
        let c = heap.alloc(layout(64, 16)).expect("c");
        unsafe {
            for i in 0..64 {
                *((a as *mut u8).add(i)) = (i as u8).wrapping_mul(7);
            }
        }
        // Freeing `b` lets `a` grow in-place into `b` without moving.
        heap.dealloc(b, layout(256, 16));
        let grown = heap.realloc(a, layout(64, 16), 200).expect("grow in place");
        assert_eq!(grown, a, "expected in-place growth into freed neighbor");
        unsafe {
            for i in 0..64 {
                assert_eq!(*((grown as *const u8).add(i)), (i as u8).wrapping_mul(7));
            }
        }
        assert_invariants(&heap);
        // Growing past `c` moves and still preserves all 200 bytes.
        let moved = heap
            .realloc(grown, layout(200, 16), 1024)
            .expect("move realloc");
        assert_ne!(moved, grown);
        unsafe {
            for i in 0..64 {
                assert_eq!(*((moved as *const u8).add(i)), (i as u8).wrapping_mul(7));
            }
        }
        heap.dealloc(c, layout(64, 16));
        heap.dealloc(moved, layout(1024, 16));
        assert_invariants(&heap);
    }
}
