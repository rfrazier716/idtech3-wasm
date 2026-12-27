//! Rust arm for the box-side check (E5 re-root): calls rust/render
//! `side_of_box` natively. Case generation mirrors driver.c exactly
//! (same LCG, same branches, same seen counters) so both arms print
//! identical lines. Faults 1-6 mirror faults.c; fault 7 is the
//! does-nothing library from stub.c (every box in front).
//!
//! usage: drive FAULT CASES

use render::{SidePlane, side_of_box};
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
    fn grid(&mut self) -> f32 {
        ((self.next32() % 9) as i32 - 4) as f32 * 16.0
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng {
        state: 0x9e37_79b9_7f4a_7c15,
    };
    let mut kinds = [0i32; 2];
    let mut answers = [0i32; 4];
    let (mut ties, mut big_bits, mut not_number) = (0, 0, 0);
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    for c in 0..cases {
        let k = rng.next32();
        let (mut mins, mut maxs) = ([0.0f32; 3], [0.0f32; 3]);
        for i in 0..3 {
            let x = if k & 1 != 0 {
                rng.grid()
            } else {
                rng.range(-200.0, 200.0)
            };
            let y = if k & 2 != 0 {
                rng.grid()
            } else {
                rng.range(-200.0, 200.0)
            };
            mins[i] = if x < y { x } else { y };
            maxs[i] = if x < y { y } else { x };
            if (k >> 20) % 50 == 0 {
                std::mem::swap(&mut mins[i], &mut maxs[i]); // inside out
            }
        }
        let mut normal = [0.0f32; 3];
        let mut kind: u8;
        if k & 4 != 0 {
            // axial, in the engine's way
            kind = ((k >> 3) % 3) as u8;
            normal[kind as usize] = if k & 0x100 != 0 { 1.0 } else { -1.0 };
        } else {
            for n in &mut normal {
                *n = rng.range(-1.0, 1.0);
            }
            if (k >> 9) % 4 == 0 {
                let i = (rng.next32() % 3) as usize;
                normal[i] = 0.0;
            }
            kind = 3 + if (k >> 11) % 3 == 0 {
                (rng.next32() % 3) as u8
            } else {
                0
            };
        }
        let mut dist = if k & 8 != 0 {
            rng.grid()
        } else {
            rng.range(-300.0, 300.0)
        };
        // SetPlaneSignbits
        let mut sign_bits: u8 = 0;
        for (j, n) in normal.iter().enumerate() {
            if *n < 0.0 {
                sign_bits |= 1 << j;
            }
        }
        if (k >> 14) % 16 == 0 {
            sign_bits = (rng.next32() % 256) as u8; // any value, 8 and up too
        }
        if (k >> 14) % 16 == 1 {
            kind = (rng.next32() % 256) as u8;
        }
        if (k >> 18) % 20 == 0 {
            // driver.c builds a pointer array (indices drawn left to
            // right), then draws the odd value before its index.
            let normal_i = (rng.next32() % 3) as usize;
            let mins_i = (rng.next32() % 3) as usize;
            let maxs_i = (rng.next32() % 3) as usize;
            let value = rng.odd();
            match rng.next32() % 4 {
                0 => dist = value,
                1 => normal[normal_i] = value,
                2 => mins[mins_i] = value,
                _ => maxs[maxs_i] = value,
            }
        }
        let plane = SidePlane {
            normal,
            dist,
            kind,
            sign_bits,
        };
        let mut n = if fault == 7 {
            1
        } else {
            i32::from(side_of_box(&plane, mins, maxs))
        };
        if fault == 1 && n == 3 {
            n = 1; // both reported as front only
        }
        if fault == 2 {
            n = match n {
                1 => 2,
                2 => 1,
                _ => n,
            }; // front and behind exchanged
        }
        if fault == 3 && kind < 3 && n != 3 {
            n = 3; // a box touching an axial plane counts as both
        }
        if fault == 4 && sign_bits >= 8 {
            n = 3; // large sign bits not zeroed
        }
        if fault == 5 && kind >= 3 && n == 2 {
            n = 3; // the far corner counts as in front too
        }
        if fault == 6 && kind >= 3 {
            // sign bits ignored: the planes' normals read as positive
            n = i32::from(side_of_box(&plane, mins, maxs)) ^ i32::from(sign_bits & 1);
        }
        writeln!(out, "{c} {n}").unwrap();
        kinds[usize::from(kind < 3)] += 1;
        answers[(n & 3) as usize] += 1;
        if kind < 3 && (dist == mins[kind as usize] || dist == maxs[kind as usize]) {
            ties += 1;
        }
        if sign_bits >= 8 {
            big_bits += 1;
        }
        if dist.is_nan() || mins[0].is_nan() || maxs[1].is_nan() {
            not_number += 1;
        }
    }
    writeln!(
        out,
        "seen: slanted, axial, front only, behind only, both, axial tie, sign bits 8 up, not a number: {} {} {} {} {} {} {} {}",
        kinds[0], kinds[1], answers[1], answers[2], answers[3], ties, big_bits, not_number
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
