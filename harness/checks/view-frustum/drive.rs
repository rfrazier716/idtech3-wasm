//! Rust arm for the view-frustum check (E5 re-root): calls
//! rust/render `bounding_planes` natively, with the copy into the
//! view and the far flag the C glue around it made. Case
//! generation mirrors driver.c exactly (same LCG, same branches,
//! same seen counters) so both arms print identical lines; the
//! seen not-a-number count comes from the clean planes, as it
//! came from the C side before. Faults 1-8 mirror faults.c;
//! fault 9 is the finds-nothing library from stub.c.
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
            1e-20,
        ];
        v[(self.next32() % 9) as usize]
    }
}

/// AnglesToAxis from q_math.c: M_PI is math.h's double (q_shared.h
/// only defines its float one if math.h has not), the angle is
/// rounded to float, and the trigonometry runs in double on it.
fn angles_to_axis(angles: [f32; 3]) -> [[f32; 3]; 3] {
    let factor = (std::f64::consts::PI * 2.0) / 360.0;
    let (sy, cy) = {
        let angle = (f64::from(angles[1]) * factor) as f32;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let (sp, cp) = {
        let angle = (f64::from(angles[0]) * factor) as f32;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let (sr, cr) = {
        let angle = (f64::from(angles[2]) * factor) as f32;
        (f64::from(angle).sin() as f32, f64::from(angle).cos() as f32)
    };
    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -1.0 * sr * sp * cy + -1.0 * cr * -sy,
        -1.0 * sr * sp * sy + -1.0 * cr * cy,
        -1.0 * sr * cp,
    ];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    [forward, right.map(|x| 0.0 - x), up]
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
    let (mut symmetric, mut off_center, mut stereo) = (0, 0, 0);
    let (mut far, mut no_far, mut not_number) = (0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = BufWriter::with_capacity(1 << 20, stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let xmax0 = rng.range(0.1, 8.0);
        let (mut xmin, mut xmax) = (-xmax0, xmax0);
        let mut ymax = rng.range(0.1, 8.0);
        let mut z_proj = rng.range(0.5, 8.0);
        let mut z_far = if k & 1 != 0 {
            rng.range(100.0, 20000.0)
        } else {
            0.0
        };
        let mut sep = 0.0;
        let mut origin = [0.0; 3];
        for x in &mut origin {
            *x = rng.range(-4000.0, 4000.0);
        }
        let mut axis = [[0.0; 3]; 3];
        for row in &mut axis {
            for x in row {
                *x = rng.range(-1.0, 1.0);
            }
        }
        if k & 2 != 0 {
            // a proper turn: unit axes
            let angles = [
                rng.range(-90.0, 90.0),
                rng.range(-180.0, 180.0),
                rng.range(-180.0, 180.0),
            ];
            axis = angles_to_axis(angles);
        }
        if k & 4 != 0 {
            xmin = -rng.range(0.1, 8.0); // off center
        }
        if k & 8 != 0 {
            sep = rng.range(-2.0, 2.0); // stereo
        }
        if (k >> 4) % 32 == 0 {
            // exact axes, signed zeros stay
            for i in 0..3 {
                for j in 0..3 {
                    axis[i][j] = if i == j { 1.0 } else { 0.0 };
                }
            }
        }
        if (k >> 4) % 32 == 1 {
            for i in 0..3 {
                for j in 0..3 {
                    axis[i][j] = if i == j { -1.0 } else { 0.0 };
                }
            }
        }
        if (k >> 9) % 40 == 0 {
            let at = (rng.next32() % 9) as usize;
            axis[at / 3][at % 3] = rng.odd();
        }
        if (k >> 9) % 40 == 1 {
            // driver.c evaluates odd() before the index draw.
            let value = rng.odd();
            let at = rng.next32() % 6;
            match at {
                0 => xmin = value,
                1 => xmax = value,
                2 => ymax = value,
                3 => z_proj = value,
                4 => z_far = value,
                _ => sep = value,
            }
        }

        let opening = render::Opening {
            x_min: xmin,
            x_max: xmax,
            y_max: ymax,
            z_proj,
        };
        let (clean_sides, _) = render::bounding_planes(origin, axis, opening, z_far, sep);
        if sep != 0.0 {
            stereo += 1;
        } else if xmin == -xmax {
            symmetric += 1;
        } else {
            off_center += 1;
        }
        if z_far != 0.0 {
            far += 1;
        } else {
            no_far += 1;
        }
        if clean_sides[0].dist.is_nan() {
            not_number += 1;
        }

        // The printed planes: the arrays faults.c spoiled, copied
        // into the marker view as the C glue copied them.
        let marker = f32::from_bits(0x5a5a5a5a);
        let mut normals = [marker; 15];
        let mut dists = [marker; 5];
        let mut signbits = [0x5ai32; 5];
        let mut count = 0usize;
        if fault != 9 {
            let (mut x_min, mut x_max, mut stereo_sep) = (xmin, xmax, sep);
            if fault == 1 {
                stereo_sep = 0.0; // stereo ignored
            }
            if fault == 2 {
                std::mem::swap(&mut x_min, &mut x_max); // lens sides exchanged
            }
            let lens = render::Opening {
                x_min,
                x_max,
                y_max: ymax,
                z_proj,
            };
            let (sides, far_plane) = render::bounding_planes(origin, axis, lens, z_far, stereo_sep);
            for plane in sides.iter().chain(far_plane.as_ref()) {
                normals[3 * count..3 * count + 3].copy_from_slice(&plane.normal);
                dists[count] = plane.dist;
                signbits[count] = i32::from(plane.signbits);
                count += 1;
            }
            if fault == 3 && count == 5 {
                count = 4; // far plane dropped
            }
            if fault == 4 {
                dists[2] += 0.001; // one distance a hair off
            }
            if fault == 5 {
                signbits[1] ^= 1; // a sign bit wrong
            }
            if fault == 6 {
                normals.swap(6, 7); // parts swapped
            }
            if fault == 7 && count == 5 {
                dists[4] = -dists[4]; // far side flipped
            }
            if fault == 8 {
                normals[9] *= 1.0001; // 0.01% off
            }
        }
        let flags = 0x1 | if count == 5 { 0x20 } else { 0 };

        write!(out, "{c} {flags}").unwrap();
        for i in 0..5 {
            if i < count {
                for v in &normals[3 * i..3 * i + 3] {
                    token(&mut out, *v);
                }
                token(&mut out, dists[i]);
                write!(out, " 3 {} 90 90", signbits[i]).unwrap();
            } else {
                for _ in 0..4 {
                    token(&mut out, marker);
                }
                write!(out, " 90 90 90 90").unwrap();
            }
        }
        writeln!(out).unwrap();
    }
    writeln!(
        out,
        "seen: symmetric, off center, stereo, far, no far, not a number: \
         {symmetric} {off_center} {stereo} {far} {no_far} {not_number}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
