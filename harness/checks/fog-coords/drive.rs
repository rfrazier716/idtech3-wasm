//! Rust arm for the fog-coords check (E5 re-root): calls
//! rust/render `Fog::coords` natively. Case generation
//! mirrors driver.c exactly (same LCG, same branches, same
//! counters) so both arms print identical lines. Faults
//! 1-10 mirror faults.c; fault 11 is the does-nothing
//! library from stub.c (writes zeros).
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
        ];
        v[(self.next32() % 8) as usize]
    }
}

fn bits(f: f32) -> String {
    if f.is_nan() {
        "nan".to_string()
    } else {
        format!("{:08x}", f.to_bits())
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut odds, mut surfaces) = (0, 0);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let n = 1 + ((k >> 12) % 12) as usize;

        let mut scale = rng.range(0.0001, 0.01);
        let has_surface = k & 1 != 0;
        let mut surface = [0.0f32; 4];
        for i in 0..3 {
            surface[i] = rng.range(-1.0, 1.0);
        }
        surface[3] = rng.range(-1.0, 1.0) * 2000.0;
        let mut model = [0.0f32; 16];
        for m in &mut model {
            *m = rng.range(-1.0, 1.0);
        }
        let (mut origin, mut eye, mut view_origin) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
        for i in 0..3 {
            origin[i] = rng.range(-4000.0, 4000.0);
            eye[i] = rng.range(-4000.0, 4000.0);
            view_origin[i] = rng.range(-4000.0, 4000.0);
        }
        let (mut axes, mut view_axes) = ([[0.0f32; 3]; 3], [[0.0f32; 3]; 3]);
        for i in 0..9 {
            axes[i / 3][i % 3] = rng.range(-1.0, 1.0);
            view_axes[i / 3][i % 3] = rng.range(-1.0, 1.0);
        }
        let mut xyz = vec![[0.0f32; 4]; n];
        for p in &mut xyz {
            // Near the surface so both sides of the plane and the cut occur.
            p[0] = origin[0] + rng.range(-2000.0, 2000.0);
            p[1] = origin[1] + rng.range(-2000.0, 2000.0);
            p[2] = origin[2] + rng.range(-2000.0, 2000.0);
            p[3] = 1.0;
        }
        if (k >> 1) % 32 == 0 {
            odds += 1;
            match rng.next32() % 4 {
                0 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 16) as usize;
                    model[i] = v;
                }
                1 => {
                    let v = rng.odd();
                    let i = (rng.next32() % 4) as usize;
                    surface[i] = v;
                }
                2 => {
                    let v = rng.odd();
                    let i = (rng.next32() % n as u32) as usize;
                    let j = (rng.next32() % 3) as usize;
                    xyz[i][j] = v;
                }
                _ => scale = rng.odd(),
            }
        }
        if has_surface {
            surfaces += 1;
        }

        // The destination holds a sentinel; past the batch it must stay.
        let mut st: Vec<[f32; 2]> = (0..n)
            .map(|i| [(333 + 2 * i) as f32, (333 + 2 * i + 1) as f32])
            .collect();

        if fault == 1 {
            model[6] = model[2];
        }
        if fault == 2 {
            let t = axes[0][1];
            axes[0][1] = axes[1][0];
            axes[1][0] = t;
        }
        let mut plane = has_surface.then_some(surface);
        if fault == 3 {
            if let Some(p) = &mut plane {
                p[3] = -p[3];
            }
        }
        if fault == 4 {
            scale = 1.0;
        }
        let count = if fault == 10 { n - 1 } else { n };
        if fault == 11 {
            for p in &mut st {
                *p = [0.0; 2];
            }
        } else {
            let at = render::FogSpot {
                model,
                origin,
                axes,
                eye,
                view_origin,
                view_forward: view_axes[0],
            };
            render::Fog { scale, plane }.coords(&at, &xyz[..count], &mut st[..count]);
            for p in &mut st[..count] {
                if fault == 5 {
                    p[0] += 1.0 / 512.0;
                }
                if fault == 6 {
                    p[1] = if p[1] < 0.5 { p[1] } else { 30.0 / 32.0 };
                }
                if fault == 7 && p[1] > 0.1 && p[1] < 0.9 {
                    p[1] += 1e-5;
                }
                if fault == 8 {
                    p[1] = if p[1] == 1.0 / 32.0 { 0.0 } else { p[1] };
                }
                if fault == 9 {
                    p.swap(0, 1);
                }
            }
        }

        write!(out, "{c} {n}").unwrap();
        for p in &st {
            write!(out, " {} {}", bits(p[0]), bits(p[1])).unwrap();
        }
        for i in 0..8 {
            write!(out, " {}", bits((333 + 2 * n + i) as f32)).unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "with surface: {surfaces}").unwrap();
    writeln!(out, "done").unwrap();
}
