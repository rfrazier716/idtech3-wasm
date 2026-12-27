//! Rust arm for the box-view check (E5 re-root): calls rust/render
//! `through_box` natively and applies the C shim's plane type, sign
//! bits and flag. Case generation mirrors driver.c exactly (same LCG,
//! same branches, same seen counter) so both arms print identical
//! lines: matrix, flags, the five planes and the untouched bytes
//! after the frustum, as concatenated hex bits with any NaN written
//! as the same token. Faults 1-8 mirror faults.c; fault 9 is the
//! does-nothing library from stub.c (writes nothing, so the matrix
//! and planes keep the 0x5a fill the driver started from).
//!
//! usage: drive FAULT CASES

use std::fmt::Write as _;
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

fn push_float(line: &mut String, x: f32) {
    let word = if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() };
    let _ = write!(line, "{word:08x}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng {
        state: 0x9e37_79b9_7f4a_7c15,
    };
    let mut odds = 0;
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut line = String::with_capacity(512);
    for c in 0..cases {
        let k = rng.next32();
        let mut bounds = [[0.0f32; 3]; 2];
        let mut origin = [0.0f32; 3];
        let mut axis = [[0.0f32; 3]; 3];
        for i in 0..3 {
            let lo = rng.range(-3000.0, 3000.0);
            let hi = rng.range(-3000.0, 3000.0);
            bounds[0][i] = if k & 1 != 0 {
                lo
            } else if lo < hi {
                lo
            } else {
                hi
            };
            bounds[1][i] = if k & 1 != 0 {
                hi
            } else if lo < hi {
                hi
            } else {
                lo
            };
            origin[i] = rng.range(-6000.0, 6000.0);
        }
        for i in 0..9 {
            axis[i / 3][i % 3] = rng.range(-1.0, 1.0);
        }
        if (k >> 1) % 32 == 0 {
            odds += 1;
            // driver.c draws the odd value before its index.
            match rng.next32() % 3 {
                0 => {
                    let value = rng.odd();
                    let i = (rng.next32() % 6) as usize;
                    bounds[i / 3][i % 3] = value;
                }
                1 => {
                    let value = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    let j = (rng.next32() % 3) as usize;
                    axis[i][j] = value;
                }
                _ => {
                    let value = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    origin[i] = value;
                }
            }
        }
        // Faults 1-3 spoil an input, as faults.c does.
        let mut b = bounds;
        let mut a = axis;
        let mut o = origin;
        if fault == 1 {
            b[0].swap(1, 2); // y and z of the low corner swapped
        }
        if fault == 2 {
            o[2] = 0.0; // camera height ignored
        }
        if fault == 3 {
            for x in &mut a[1] {
                *x = -*x; // left flipped
            }
        }
        let fill = f32::from_bits(0x5a5a_5a5a);
        let (mut matrix, mut planes) = if fault == 9 {
            ([fill; 16], [([fill; 3], fill); 5])
        } else {
            let view = render::through_box(b, a, o);
            (view.matrix, view.planes)
        };
        // Faults 4-8 spoil an output, as faults.c does (planes flat:
        // normal then distance, five times).
        if fault == 4 {
            planes[4].1 = planes[3].1; // far distance from the top side
        }
        if fault == 5 {
            matrix[14] += 0.001; // depth offset slightly off
        }
        if fault == 6 {
            matrix[13] = -matrix[13]; // vertical centre sign
        }
        if fault == 7 {
            planes[0].1 *= 1.0000001; // one step off
        }
        if fault == 8 {
            matrix[10] *= 0.5; // depth scale
        }
        line.clear();
        let _ = write!(line, "{c} ");
        for x in matrix {
            push_float(&mut line, x);
        }
        // The C shim: flags |= VPF_FARPLANEFRUSTUM on the driver's 0x10.
        let _ = write!(line, "{:08x}", 0x10 | 0x40);
        for (normal, dist) in planes {
            for x in normal {
                push_float(&mut line, x);
            }
            push_float(&mut line, dist);
            // The C shim: type = PLANE_NON_AXIAL, then SetPlaneSignbits.
            let _ = write!(line, "{:08x}", 3);
            let sign_bits: u32 = (0..3)
                .map(|j| u32::from(normal[j] < 0.0) << j)
                .sum();
            let _ = write!(line, "{sign_bits:08x}");
        }
        // The sixth plane slot stays as filled.
        for _ in 0..5 {
            let _ = write!(line, "{:08x}", 0x5a5a_5a5au32);
        }
        writeln!(out, "{line}").unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "done").unwrap();
}
