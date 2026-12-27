//! Rust arm for the fog-fade check (E5 re-root): calls
//! rust/render `Density::fade` natively. Case generation
//! mirrors driver.c exactly (same LCG, same branches, same
//! counters, same density table) so both arms print
//! identical lines. Faults 1-7 mirror faults.c; fault 8 is
//! the does-nothing library from stub.c (fades nothing).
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
            1.0 / 32.0,
            31.0 / 32.0,
            1.0 / 512.0,
            1.0 / 512.0 + 1.0 / 64.0,
        ];
        v[(self.next32() % 12) as usize]
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut odds, mut faded) = (0, 0);
    // The shape the renderer fills the table with (FOG_TABLE_SIZE).
    let table: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).sqrt()).collect();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let n = 1 + ((k >> 12) % 16) as usize;
        let mut chosen = vec![[0.0f32; 2]; n];
        for st in &mut chosen {
            st[0] = rng.range(-0.1, 1.5);
            st[1] = if rng.next32() % 5 == 0 {
                rng.range(0.0, 1.0)
            } else if rng.next32() & 1 != 0 {
                1.0 / 32.0 + rng.range(0.0, 0.97)
            } else {
                31.0 / 32.0
            };
            if rng.next32() % 10 == 0 {
                st[0] = rng.range(0.0, 0.2);
            }
            if st[1] > 1.0 {
                st[1] = 1.0;
            }
        }
        if (k >> 1) % 32 == 0 {
            odds += 1;
            let v = rng.odd();
            let i = (rng.next32() % n as u32) as usize;
            let j = (rng.next32() & 1) as usize;
            chosen[i][j] = v;
        }
        // The colors hold random bytes; past the batch a sentinel.
        let mut colors = vec![[0u8; 4]; n];
        for color in &mut colors {
            for b in color {
                *b = rng.next32() as u8;
            }
        }
        let tail: Vec<u8> = (0..8).map(|i| (77 + n * 4 + i) as u8).collect();
        let before = colors.clone();

        if fault != 8 {
            let size = if fault == 1 {
                table.len() - 1
            } else {
                table.len()
            };
            let count = if fault == 2 { n - 1 } else { n };
            let spoiled: Vec<f32>;
            let density: &[f32] = if fault == 3 {
                spoiled = (0..size).map(|i| table[size - 1 - i]).collect();
                &spoiled
            } else if fault == 4 {
                spoiled = (0..size).map(|i| 1.0 - table[i]).collect();
                &spoiled
            } else {
                &table[..size]
            };
            render::Density(density).fade(&chosen[..count], &mut colors[..count]);
            for color in &mut colors[..count] {
                if fault == 5 {
                    color[3] = 0;
                }
                if fault == 6 && color[0] != 0 {
                    color[0] -= 1;
                }
                if fault == 7 {
                    color.swap(0, 2);
                }
            }
        }
        if colors != before {
            faded += 1;
        }

        write!(out, "{c} {n} ").unwrap();
        for color in &colors {
            for b in color {
                write!(out, "{b:02x}").unwrap();
            }
        }
        for b in &tail {
            write!(out, "{b:02x}").unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "faded: {faded}").unwrap();
    writeln!(out, "done").unwrap();
}
