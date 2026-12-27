//! Rust arm for the view-matrix check (E5 re-root): calls
//! rust/render `Camera::world_to_eye` natively, with the reset
//! orientation and world copy the C glue around it made. Case
//! generation mirrors driver.c exactly (same LCG, same branches,
//! same odd counter) so both arms print identical lines. Faults
//! 1-8 mirror faults.c; fault 9 is the zero-matrix library from
//! stub.c.
//!
//! usage: drive FAULT CASES

use std::io::{BufWriter, Write};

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

fn token(out: &mut impl Write, v: f32) {
    if v.is_nan() {
        write!(out, " nan").unwrap();
    } else {
        write!(out, " {:08x}", v.to_bits()).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let mut odds = 0;
    let stdout = std::io::stdout();
    let mut out = BufWriter::with_capacity(1 << 20, stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let mut origin = [0.0; 3];
        let mut axes = [[0.0; 3]; 3];
        for x in &mut origin {
            *x = rng.range(-4000.0, 4000.0);
        }
        for axis in &mut axes {
            for x in axis {
                *x = rng.range(-1.0, 1.0);
            }
        }
        if k % 4 == 0 {
            // the axes of a real camera: unit and apart
            axes = [[0.0; 3]; 3];
            axes[0][(rng.next32() % 3) as usize] = 1.0;
            axes[1][if rng.next32() % 2 != 0 { 1 } else { 2 }] = 1.0;
            axes[2][0] = 1.0;
        }
        if (k >> 2) % 32 == 0 {
            odds += 1;
            // driver.c evaluates odd() before the index draws.
            if rng.next32() % 2 != 0 {
                let value = rng.odd();
                let at = (rng.next32() % 3) as usize;
                origin[at] = value;
            } else {
                let value = rng.odd();
                let (i, j) = ((rng.next32() % 3) as usize, (rng.next32() % 3) as usize);
                axes[i][j] = value;
            }
        }

        // Faults 1-3 spoil an input before the call, as faults.c did.
        let (mut p, mut a) = (origin, axes);
        if fault == 1 {
            let t = a[0][1];
            a[0][1] = a[1][0];
            a[1][0] = t; // axes partly transposed
        }
        if fault == 2 {
            p[0] = 0.0; // x of the position ignored
        }
        if fault == 3 {
            a[2].swap(0, 1); // up axis crossed
        }
        let mut matrix = if fault == 9 {
            [0.0; 16] // the zero-matrix library
        } else {
            render::Camera { origin: p, axes: a }.world_to_eye()
        };
        if fault == 4 {
            matrix[15] = 0.0; // last element lost
        }
        if fault == 5 {
            matrix[13] = -matrix[13]; // y of the position flipped
        }
        if fault == 6 {
            matrix[3] = 1.0; // bottom row spoiled
        }
        if fault == 7 {
            matrix[12] += 1e-4 * if matrix[12] != 0.0 { matrix[12] } else { 1.0 };
        }
        if fault == 8 {
            matrix[0] = -matrix[0]; // sign of a rotation entry
        }

        // The reset orientation the C glue made, and its world copy:
        // origin zero, axes identity, view origin the camera's,
        // transform matrix zero.
        let mut orientation = [0.0f32; 47];
        orientation[3] = 1.0;
        orientation[7] = 1.0;
        orientation[11] = 1.0;
        orientation[12..15].copy_from_slice(&origin);
        orientation[15..31].copy_from_slice(&matrix);
        let world = orientation;
        let origin_zero = orientation[0..3].iter().all(|v| v.to_bits() == 0);
        let axis_identity = (0..9).all(|i| {
            let want: f32 = if i / 3 == i % 3 { 1.0 } else { 0.0 };
            orientation[3 + i].to_bits() == want.to_bits()
        });
        let transform_zero = orientation[31..47].iter().all(|v| v.to_bits() == 0);
        let world_same = orientation
            .iter()
            .zip(&world)
            .all(|(x, y)| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()));

        write!(out, "{c}").unwrap();
        for v in &orientation[12..15] {
            token(&mut out, *v);
        }
        for v in &orientation[15..31] {
            token(&mut out, *v);
        }
        writeln!(
            out,
            " {} {} {} {}",
            i32::from(origin_zero),
            i32::from(axis_identity),
            i32::from(transform_zero),
            i32::from(world_same)
        )
        .unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "done").unwrap();
}
