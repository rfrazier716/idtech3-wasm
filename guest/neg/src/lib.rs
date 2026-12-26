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
        // i64 comparisons, false paths with nonzero lo words (Neon
        // review blocker 1: false branches skipped the store of 0,
        // leaving a.lo in the result). Bits pack signed then
        // unsigned lt/gt/le/ge/eq/ne for 1 vs 2, then lt/gt/le/ge
        // for 0x1_0000_0005 vs 2, then le/ge for -5 vs -2.
        30 => {
            let a = (arg0 as i64) + 1;
            let b = 2i64;
            let big = (((arg0 as u64) + 1) << 32) | 5;
            let neg = (arg0 as i64) - 5;
            let mut bits = 0i32;
            let mut bit = 0;
            for v in [
                a < b, a > b, a <= b, a >= b, a == b, a != b,
                (a as u64) < (b as u64), (a as u64) > (b as u64),
                (a as u64) <= (b as u64), (a as u64) >= (b as u64),
                big < 2, big > 2, big <= 2, big >= 2,
                neg <= -2, neg >= -2, neg < -2, neg > -2,
            ] {
                if v {
                    bits |= 1 << bit;
                }
                bit += 1;
            }
            bits
        }
        // i64 block carry overlapping its source by one slot (Neon
        // review blocker 2: copy_slots order inverted). The pad
        // value sits below the loop result on the operand stack, so
        // the break carry copies the i64 down over its own lo word.
        31 => {
            let pad = arg0 + 7;
            let pair = (pad, loop {
                break ((pad as u64) | (0xAABB_CCDDu64 << 32));
            });
            (pair.0) ^ (pair.1 as i32) ^ ((pair.1 >> 32) as i32)
        }
        // f32.convert_i32_u boundary (Neon review blocker 3:
        // double rounding). arg0 carries the u32 bits.
        32 => ((arg0 as u32) as f32).to_bits() as i32,
        // Overlapping memory.copy both directions (memmove
        // semantics) plus memory.fill.
        33 => unsafe {
            let mut buf = [0u8; 32];
            for i in 0..32 {
                buf[i] = (i as u8) + (arg0 as u8);
            }
            core::ptr::copy(buf.as_ptr(), buf.as_mut_ptr().add(1), 31);
            core::ptr::copy(buf.as_ptr().add(4), buf.as_mut_ptr(), 28);
            core::ptr::write_bytes(buf.as_mut_ptr().add(28), 0x5A, 4);
            buf.iter().map(|b| *b as i32).sum::<i32>()
        },
        // Large memory.copy/memory.fill through the outlined
        // helper and traps, runtime length so LLVM cannot
        // scalarize it away. arg0 = length (check uses 8192).
        34 => unsafe {
            static mut SRC: [u8; 8192] = [0; 8192];
            static mut DST: [u8; 8192] = [0; 8192];
            let n = (arg0 as usize).min(8192);
            for i in 0..n {
                SRC[i] = (i % 251) as u8;
            }
            core::ptr::copy_nonoverlapping(SRC.as_ptr(), DST.as_mut_ptr(), n);
            core::ptr::write_bytes(DST.as_mut_ptr().add(n / 2), 0xA5, n / 2);
            DST[..n].iter().map(|b| *b as i32).sum::<i32>()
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
