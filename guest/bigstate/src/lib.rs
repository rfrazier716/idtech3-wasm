//! Large-state guest fixture: a 64 KiB state array held by value in
//! the runtime state cell, with no `Box`.
//!
//! This is the shape in-place dispatch exists for. The shadow stack
//! is 64 KiB (guest/README.md memory layout), so a dispatch that
//! moves the state out of its cell per activation cannot hold this
//! state on the stack at all, let alone copy it twice per call.
//! In-place dispatch borrows the cell contents, so the state never
//! leaves its static slot and its address is stable across
//! activations, which trap-published arrays also rely on.
//!
//! Commands:
//!   0 fill the array with a pattern, return its byte sum
//!   1 verify the pattern sum again, return sum + frame count
//!   2 re-enter vmMain(200) through the probe trap mid-handler,
//!     then verify the array survived the nested activation
//!   200 nested-only counter (answered by the nested handler)
#![no_std]

qvm_runtime::arena_allocator!(64 * 1024);
qvm_runtime::panic_handler!();

extern "C" {
    fn trap_Print(text: *const u8);
    // Same probe-only reenter trap as guest/probe: the check runner
    // answers it by re-entering vmMain(200) before returning.
    fn trap_ProbeReenter() -> i32;
}

const STATE_BYTES: usize = 64 * 1024;

struct Big {
    buf: [u8; STATE_BYTES],
    frame: i32,
}

// The point of the fixture: the state is larger than the whole
// shadow stack, so it can only ever live in the cell.
const _: () = assert!(core::mem::size_of::<Big>() > STATE_BYTES);

qvm_runtime::guest_state!(Big);

fn init(slot: &mut core::mem::MaybeUninit<Big>, _args: &[i32; 13]) {
    // Field-by-field in place: the state is larger than the shadow
    // stack, so no Big value may ever exist outside the cell slot.
    let ptr = slot.as_mut_ptr();
    unsafe {
        core::ptr::write_bytes(core::ptr::addr_of_mut!((*ptr).buf), 0, 1);
        core::ptr::addr_of_mut!((*ptr).frame).write(0);
    }
}

fn pattern_sum(buf: &[u8; STATE_BYTES]) -> i32 {
    buf.iter().map(|b| *b as i32).sum()
}

fn handle(big: &mut Big, args: &[i32; 13]) -> i32 {
    match args[0] {
        0 => {
            for (i, byte) in big.buf.iter_mut().enumerate() {
                *byte = (i as u32).wrapping_mul(31).wrapping_add(7) as u8;
            }
            big.frame = 0;
            unsafe { trap_Print(b"bigstate: init\n\0".as_ptr()) };
            pattern_sum(&big.buf)
        }
        1 => {
            big.frame += 1;
            pattern_sum(&big.buf) + big.frame
        }
        2 => {
            let before = big.buf[12345] as i32;
            let nested_result = unsafe { trap_ProbeReenter() };
            // Outer state must be intact after the nested activation,
            // and the nested handler must not have seen it.
            nested_result + before + big.buf[STATE_BYTES - 1] as i32
        }
        3 => big.buf[(args[1] as usize) % STATE_BYTES] as i32,
        _ => -1,
    }
}

fn nested(args: &[i32; 13]) -> i32 {
    use core::sync::atomic::{AtomicI32, Ordering};
    static NESTED_COUNT: AtomicI32 = AtomicI32::new(0);
    if args[0] == 200 {
        NESTED_COUNT.fetch_add(1, Ordering::Relaxed) + 1000
    } else {
        -2
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| qvm_runtime::dispatch(args, &STATE, init, handle, nested));
