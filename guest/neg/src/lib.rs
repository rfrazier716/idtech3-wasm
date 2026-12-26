//! Negative-test guest. Default build: truncating casts + i64 basics
//! (must translate and run correctly). Features add one unsupported
//! shape each (translator must fail loudly naming the opcode).
#![no_std]
use core::panic::PanicInfo;

extern "C" {
    fn trap_Error(text: *const u8) -> !;
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe { trap_Error(b"neg panic\0".as_ptr()) }
}

#[no_mangle]
pub extern "C" fn vmMain(command: i32, arg0: i32, _arg1: i32, _arg2: i32) -> i32 {
    match command {
        // truncating float->int casts, input from arg bits to defeat folding
        0 => (f32::from_bits(arg0 as u32)) as i32,
        1 => (f32::from_bits(arg0 as u32)) as u32 as i32,
        // i64 basics: add, shift, compare; return lo/hi folded
        2 => {
            let x = (arg0 as i64) + 0x1_0000_0005i64;
            let y = x << 3;
            let z = y >> 2;
            (z as i32) ^ ((z >> 32) as i32) ^ ((z > 0) as i32)
        }
        3 => {
            let x = -((arg0 as i64) + 8);
            let y = x >> 1; // arithmetic
            (y as i32) ^ ((y >> 32) as i32)
        }
        // i64 mul/div/rem/rot/count, expected values in check.py
        4 => (((arg0 as i64) * 1_000_003i64) >> 16) as i32,
        5 => (((arg0 as u64) * 0x9E37_79B9_7F4A_7C15u64) >> 32) as i32,
        6 => (((arg0 as i64) + 10_000_000_000i64) / 7) as i32,
        7 => (((arg0 as i64) + 10_000_000_000i64) % 7) as i32,
        8 => (((arg0 as u64) + 0xFFFF_FFFF_0000_0000u64) / 0x1_0000_0007u64) as i32,
        9 => ((arg0 as u64).rotate_left(13) >> 8) as i32,
        20 => (arg0 as u64).leading_zeros() as i32,
        21 => (arg0 as u64).count_ones() as i32,
        22 => (arg0 as u32).leading_zeros() as i32,
        23 => (arg0 as u32).trailing_zeros() as i32,
        24 => (arg0 as u32).count_ones() as i32,
        25 => (arg0 as u32).rotate_right(5) as i32,
        26 => (-((arg0 as i64) + 100) / 7) as i32,
        27 => (-((arg0 as i64) + 100) % 7) as i32,
        28 => {
            let src: &[u8; 20] = b"padding-content-here";
            let mut dst = [0u8; 20];
            dst.copy_from_slice(src);
            dst.iter().map(|b| *b as i32).sum::<i32>()
        }
        29 => unsafe {
            let src: &[u8; 16] = b"0123456789abcdef";
            let mut dst = [0u8; 16];
            let v = core::ptr::read_unaligned(src.as_ptr() as *const u64);
            core::ptr::write_unaligned(dst.as_mut_ptr() as *mut u64, v);
            let v2 = core::ptr::read_unaligned(src.as_ptr().add(8) as *const u64);
            core::ptr::write_unaligned(dst.as_mut_ptr().add(8) as *mut u64, v2);
            dst.iter().map(|b| *b as i32).sum::<i32>()
        },
        #[cfg(feature = "f64case")]
        10 => ((arg0 as f64) * 1.5) as i32,
        // i64 division was a loud-rejection case in M0; M2 implements it,
        // so command 6 above is its correctness case instead.
        #[cfg(feature = "grow")]
        12 => unsafe { core::arch::wasm32::memory_grow(0, 1) as i32 },
        _ => -1,
    }
}
