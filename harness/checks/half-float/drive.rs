//! Rust arm for the half-float check (E5 re-root): calls
//! rust/render `to_half` and `from_half` natively. Case
//! generation mirrors driver.c exactly (same LCG, same
//! branches, same seen counters) so both arms print
//! identical lines. Faults 1-8 mirror faults.c; fault 9 is
//! the does-nothing library from stub.c (both answers 0).
//!
//! usage: drive FAULT CASES

use std::io::Write;

struct Rng(u64);

impl Rng {
    fn next32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(100000);
    let mut rng = Rng(0x1234567);
    let (mut zero, mut tiny, mut huge, mut neg, mut special, mut ordinary) = (0, 0, 0, 0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let bits: u32 = if c < 8 {
            (if c & 1 != 0 { 0x80000000 } else { 0 }) | (c as u32 >> 1) * 0x3f800000 / 3
        } else if k % 6 == 0 {
            (rng.next32() << 8) ^ rng.next32()
        } else if k % 6 == 1 {
            (rng.next32() & 0x807fffff) | ((90 + rng.next32() % 30) << 23)
        } else if k % 6 == 2 {
            (rng.next32() & 0x807fffff) | ((135 + rng.next32() % 25) << 23)
        } else if k % 6 == 3 {
            (rng.next32() & 0x807fffff) | ((0xff * (rng.next32() & 1)) << 23)
        } else {
            (((rng.next32() % 20001) as i32 - 10000) as f32 / 256.0).to_bits()
        };
        let value = f32::from_bits(bits);
        let e = bits >> 23 & 0xff;
        if bits & 0x7fffffff == 0 {
            zero += 1;
        } else if e < 113 {
            tiny += 1;
        } else if e > 142 && e != 255 {
            huge += 1;
        } else if e == 255 {
            special += 1;
        } else {
            ordinary += 1;
        }
        if bits >> 31 != 0 {
            neg += 1;
        }
        let mut half = if fault == 9 {
            0
        } else {
            render::to_half(value)
        };
        if fault == 1 && value == 0.0 {
            half = 0x0400;
        }
        if fault == 2 && half & 0x7c00 == 0x7c00 {
            half &= 0x83ff;
        }
        if fault == 3 {
            half &= 0x7fff;
        }
        if fault == 4 && half & 1 != 0 {
            half ^= 1;
        }
        writeln!(out, "f {c} {bits:08x} {half:04x}").unwrap();
    }
    for h in 0..65536u32 {
        let half = h as u16;
        let mut value = if fault == 9 {
            0.0
        } else {
            render::from_half(half)
        };
        if fault == 5 && half == 0 {
            value = 0.0;
        }
        if fault == 6 && half == 0x8000 {
            value = 0.0;
        }
        if fault == 7 && half & 0x7c00 == 0x7c00 {
            value = 65504.0;
        }
        if fault == 8 && half & 0x3ff == 0x155 {
            value = -value;
        }
        writeln!(out, "h {h} {:08x}", value.to_bits()).unwrap();
    }
    writeln!(
        out,
        "seen: zero, tiny, huge, negative, inf or nan, ordinary: {zero} {tiny} {huge} {neg} {special} {ordinary}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
