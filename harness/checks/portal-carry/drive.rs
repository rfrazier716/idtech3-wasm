//! Rust arm for the portal-carry check (E5 re-root): calls
//! rust/render `carried` natively. Case generation mirrors
//! driver.c exactly (same LCG, same branches, same odd counter)
//! so both arms print identical lines. Faults 1-8 mirror
//! faults.c; fault 9 is the writes-nothing library from stub.c.
//! The view buffer keeps the C marker layout (664 bytes in the
//! wasm32 viewParms_t, eye at 0, axes at 12, portal plane at
//! 408) so the untouched-rest token means the same thing.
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
    fn stance(&mut self) -> [f32; 12] {
        let mut f = [0.0; 12];
        for (i, x) in f.iter_mut().enumerate() {
            *x = if i < 3 {
                self.range(-4000.0, 4000.0)
            } else {
                self.range(-1.0, 1.0)
            };
        }
        f
    }
}

fn stance(f: [f32; 12]) -> render::Stance {
    render::Stance {
        origin: [f[0], f[1], f[2]],
        axes: [[f[3], f[4], f[5]], [f[6], f[7], f[8]], [f[9], f[10], f[11]]],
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
        let mut eye = rng.stance();
        let mut surface = rng.stance();
        let mut camera = rng.stance();
        if k & 1 != 0 {
            camera = surface; // a mirror: both alike
        }
        if (k >> 1) % 32 == 0 {
            odds += 1;
            let which = rng.next32() % 3;
            // driver.c evaluates odd() before the index draw.
            let value = rng.odd();
            let at = (rng.next32() % 12) as usize;
            match which {
                0 => eye[at] = value,
                1 => surface[at] = value,
                _ => camera[at] = value,
            }
        }

        // Faults 1-4 spoil an input before the call, as faults.c did.
        let (mut e, mut s, mut cam) = (eye, surface, camera);
        if fault == 1 {
            s.swap(0, 1); // surface origin x and y swapped
        }
        if fault == 2 {
            cam[2] = 0.0; // camera height ignored
        }
        if fault == 3 {
            cam.swap(3, 6); // two camera axes crossed
        }
        if fault == 4 {
            e[2] = 0.0; // eye height ignored
        }

        let marker = f32::from_bits(0x77777777);
        let (mut origin, mut axes, mut plane) = if fault == 9 {
            // The writes-nothing library: the marker stays.
            ([marker; 3], [[marker; 3]; 3], [marker; 4])
        } else {
            let (out_stance, flat) = render::carried(stance(e), stance(s), stance(cam));
            (
                out_stance.origin,
                out_stance.axes,
                [flat.normal[0], flat.normal[1], flat.normal[2], flat.dist],
            )
        };
        if fault == 5 {
            plane[3] = -plane[3]; // plane distance sign
        }
        if fault == 6 {
            axes[2][2] = -axes[2][2]; // up flipped
        }
        if fault == 7 {
            origin[0] *= 1.0000001; // one step off
        }
        if fault == 8 {
            plane[0] = -plane[0]; // plane faces the wrong way
        }

        // The marker buffer, written only where the C glue writes.
        let mut view = [0x77u8; 664];
        let mut put = |at: usize, values: &[f32]| {
            for (i, v) in values.iter().enumerate() {
                view[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_bits().to_le_bytes());
            }
        };
        if fault != 9 {
            put(0, &origin);
            put(12, &axes.concat());
            put(408, &plane);
        }
        let rest = view
            .iter()
            .enumerate()
            .all(|(i, &b)| (0..48).contains(&i) || (408..424).contains(&i) || b == 0x77);
        let plane_type = view[424];
        let signbits = view[425];

        write!(out, "{c}").unwrap();
        for v in origin {
            token(&mut out, v);
        }
        for axis in axes {
            for v in axis {
                token(&mut out, v);
            }
        }
        for v in plane {
            token(&mut out, v);
        }
        writeln!(out, " {plane_type} {signbits} {}", i32::from(rest)).unwrap();
    }
    writeln!(out, "odd values: {odds}").unwrap();
    writeln!(out, "done").unwrap();
}
