//! Rust arm for the far-clip check (E5 re-root): calls rust/render
//! `far_clip` natively (with the platform single-precision root, as
//! the old wrapper passed sqrtf) and applies the C shim's no-world
//! case. Case generation mirrors driver.c exactly (same LCG, same
//! branches, same seen counters) so both arms print identical lines,
//! zFar as hex bits with any NaN written as the same token. Faults
//! 1-6 mirror faults.c and apply only to world views, as the old
//! wrapper was only called for them; fault 7 is the does-nothing
//! library from stub.c (answers zero).
//!
//! usage: drive FAULT CASES

use std::io::{BufWriter, Write};

struct Rng {
    state: u64,
}

impl Rng {
    fn next32(&mut self) -> u32 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 33) as u32
    }
    fn unit(&mut self) -> f32 {
        (self.next32() & 0xffffff) as f32 / 16777216.0
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
    fn odd(&mut self) -> f32 {
        let v = [
            0.0,
            -0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            1e30,
            -1e30,
            1e-30,
        ];
        v[(self.next32() % 8) as usize]
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng {
        state: 0x9e37_79b9_7f4a_7c15,
    };
    let (mut odds, mut worlds) = (0, 0);
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    for c in 0..cases {
        let k = rng.next32();
        let mut bounds = [[0.0f32; 3]; 2];
        let mut eye = [0.0f32; 3];
        for i in 0..3 {
            let mut lo = rng.range(-5000.0, 5000.0);
            let mut hi = rng.range(-5000.0, 5000.0);
            if k & 1 != 0 {
                std::mem::swap(&mut lo, &mut hi); // low corner above the high one
            }
            bounds[0][i] = if k & 2 != 0 {
                lo
            } else if lo < hi {
                lo
            } else {
                hi
            };
            bounds[1][i] = if k & 2 != 0 {
                hi
            } else if lo < hi {
                hi
            } else {
                lo
            };
            eye[i] = rng.range(-6000.0, 6000.0);
        }
        if (k >> 2) % 32 == 0 {
            odds += 1;
            // driver.c draws the odd value before its index.
            if rng.next32() % 2 != 0 {
                let value = rng.odd();
                let i = (rng.next32() % 2) as usize;
                let j = (rng.next32() % 3) as usize;
                bounds[i][j] = value;
            } else {
                let value = rng.odd();
                let i = (rng.next32() % 3) as usize;
                eye[i] = value;
            }
        }
        let no_world = (k >> 8) % 8 == 0;
        worlds += i32::from(!no_world);
        let answer = if no_world {
            2048.0 // the C shim's no-world case
        } else if fault == 7 {
            0.0
        } else {
            // Faults 1-4 spoil an input, as faults.c does.
            let mut b = bounds;
            let mut e = eye;
            if fault == 1 {
                b[0][0] = b[1][0]; // one x end lost
            }
            if fault == 2 {
                e[2] = 0.0; // eye height ignored
            }
            if fault == 3 {
                b[1][2] = b[0][2]; // high z end lost
            }
            if fault == 4 {
                e[0] = -e[0]; // eye sign
            }
            let mut r = render::far_clip(b, e, f32::sqrt);
            if fault == 5 {
                r += 0.01; // slightly off
            }
            if fault == 6 {
                r *= 1.0000001; // one step off
            }
            r
        };
        let word = if answer.is_nan() {
            0x7fc0_0000
        } else {
            answer.to_bits()
        };
        writeln!(out, "{c} {word:08x}").unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "world views: {worlds}").unwrap();
    writeln!(out, "done").unwrap();
}
