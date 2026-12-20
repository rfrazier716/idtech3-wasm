//! Rust allocations come from the C heap while both languages share one
//! linear memory.
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::c_void;

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn free(block: *mut c_void);
}

/// What `malloc` guarantees on wasm32.
const MALLOC_ALIGN: usize = 8;

struct CHeap;

// SAFETY: malloc and free satisfy the contract for alignments up to
// MALLOC_ALIGN; larger ones are refused. Neither can longjmp or call back.
unsafe impl GlobalAlloc for CHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > MALLOC_ALIGN {
            return core::ptr::null_mut();
        }
        unsafe { malloc(layout.size()) }.cast()
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        unsafe { free(block.cast()) }
    }
}

#[global_allocator]
static HEAP: CHeap = CHeap;
