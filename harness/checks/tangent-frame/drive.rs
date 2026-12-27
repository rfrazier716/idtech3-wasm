//! Rust arm for the tangent-frame check (E5 re-root): calls
//! rust/render `picture_axes` and `VertexFrame::at` natively.
//! Case generation mirrors driver.c exactly (same LCG, same
//! branches, same seen counters) so both arms print identical
//! lines. The frame inputs and seen counters come from the clean
//! axes and frame, as they came from the C side before; faults
//! 1-12 mirror faults.c and spoil only the printed results.
//! Fault 13 is the finds-nothing library from stub.c.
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
    fn maybe_odd(&mut self, v: &mut [f32]) {
        if self.next32() % 24 == 0 {
            // driver.c evaluates odd() before the index draw.
            let value = self.odd();
            let at = (self.next32() % v.len() as u32) as usize;
            v[at] = value;
        }
    }
}

/// VectorNormalize from q_math.c: the root in double, rounded to
/// float, then the reciprocal in float.
fn normalize(v: &mut [f32; 3]) {
    let length = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if length != 0.0 {
        let inverse = 1.0 / (f64::from(length).sqrt() as f32);
        for x in v {
            *x *= inverse;
        }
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
    let (mut no_area, mut mirrored, mut unmirrored) = (0, 0, 0);
    let (mut no_tangent, mut not_number, mut no_bitangent) = (0, 0, 0);
    let stdout = std::io::stdout();
    let mut out = BufWriter::with_capacity(1 << 20, stdout.lock());

    for c in 0..cases {
        let k = rng.next32();
        let mut v = [[0.0; 3]; 3];
        let mut w = [[0.0; 2]; 3];
        for i in 0..3 {
            v[i] = [
                rng.range(-2000.0, 2000.0),
                rng.range(-2000.0, 2000.0),
                rng.range(-2000.0, 2000.0),
            ];
            w[i] = [rng.range(-4.0, 4.0), rng.range(-4.0, 4.0)];
            rng.maybe_odd(&mut v[i]);
            rng.maybe_odd(&mut w[i]);
        }
        match k % 8 {
            0 => w[1] = w[0], // two corners the same: no area
            1 => {
                w[2] = w[0];
                w[1] = w[0];
            }
            2 => {
                w[2][0] = 2.0 * w[1][0] - w[0][0];
                w[2][1] = 2.0 * w[1][1] - w[0][1];
            } // on a line
            3 => {
                for corner in &mut w {
                    corner[0] = corner[0].floor() / 8.0;
                    corner[1] = corner[1].floor() / 8.0;
                }
            } // grid, exact
            4 => {
                for corner in &mut v {
                    for x in corner {
                        *x = (*x / 64.0).floor();
                    }
                }
            }
            _ => {}
        }
        let (clean_s, clean_t) = render::picture_axes(v, w);
        if clean_s == [0.0; 3] {
            no_area += 1;
        }
        if clean_s[0].is_nan() {
            not_number += 1;
        }

        // The printed axes, with faults 1-6 as faults.c spoiled them.
        let (mut s, mut t) = if fault == 13 {
            ([0.0; 3], [0.0; 3])
        } else {
            let (mut corners, mut picture) = (v, w);
            if fault == 1 {
                picture.swap(1, 2); // two corners of the picture swapped
            }
            if fault == 2 {
                corners.swap(1, 2); // two corners of the triangle swapped
            }
            render::picture_axes(corners, picture)
        };
        if fault == 3 {
            std::mem::swap(&mut s, &mut t); // axes exchanged
        }
        if fault == 4 {
            t[2] = -t[2]; // z of t mirrored
        }
        if fault == 5 && s == [0.0; 3] {
            s[0] = 1.0; // no area gets a direction
        }
        if fault == 6 {
            s[1] *= 1.0001; // one part 0.01% off
        }

        // The frame: sometimes with these directions, sometimes
        // with unrelated ones. The directions are the clean ones,
        // as the C side supplied them before.
        let mut normal = [
            rng.range(-1.0, 1.0),
            rng.range(-1.0, 1.0),
            rng.range(-1.0, 1.0),
        ];
        if k & 8 != 0 {
            normalize(&mut normal);
        }
        let (mut sdir, mut tdir) = if k & 16 != 0 {
            (clean_s, clean_t)
        } else {
            let mut sdir = [0.0; 3];
            let mut tdir = [0.0; 3];
            for i in 0..3 {
                sdir[i] = rng.range(-3.0, 3.0);
                tdir[i] = rng.range(-3.0, 3.0);
            }
            (sdir, tdir)
        };
        if (k >> 5) % 8 == 0 {
            // along the normal: no tangent. The VectorScale macro
            // evaluates its scale once per component.
            sdir = [
                normal[0] * rng.range(-2.0, 2.0),
                normal[1] * rng.range(-2.0, 2.0),
                normal[2] * rng.range(-2.0, 2.0),
            ];
        }
        if (k >> 5) % 8 == 1 {
            sdir = [0.0; 3];
        }
        rng.maybe_odd(&mut normal);
        rng.maybe_odd(&mut sdir);
        rng.maybe_odd(&mut tdir);
        let want_bitangent = (k >> 8) % 4 != 0;
        if !want_bitangent {
            no_bitangent += 1;
        }

        let clean = render::VertexFrame::at(normal, sdir, tdir);
        if clean.handedness < 0.0 {
            mirrored += 1;
        } else {
            unmirrored += 1;
        }
        if clean.tangent == [0.0; 3] {
            no_tangent += 1;
        }

        // The printed frame, with faults 7-12 as faults.c spoiled it.
        let marker = f32::from_bits(0x55555555);
        let (mut tangent, mut bitangent, mut handedness) = if fault == 13 {
            (
                [0.0; 3],
                if want_bitangent {
                    [0.0; 3]
                } else {
                    [marker; 3]
                },
                1.0,
            )
        } else {
            let n = if fault == 7 {
                normal.map(|x| -x) // normal reversed
            } else {
                normal
            };
            let frame = render::VertexFrame::at(n, sdir, tdir);
            (
                frame.tangent,
                if want_bitangent {
                    frame.bitangent
                } else {
                    [marker; 3]
                },
                frame.handedness,
            )
        };
        if fault == 8 {
            handedness = -handedness; // handedness reversed
        }
        if fault == 9 && handedness < 0.0 {
            handedness = 1.0; // mirror never found
        }
        if fault == 10 && want_bitangent {
            bitangent[0] = -bitangent[0]; // bitangent x flipped
        }
        if fault == 11 {
            tangent.swap(0, 1); // parts swapped
        }
        if fault == 12 && want_bitangent {
            bitangent.swap(0, 1);
        }

        write!(out, "{c}").unwrap();
        for v in s.iter().chain(&t).chain(&tangent).chain(&bitangent) {
            token(&mut out, *v);
        }
        token(&mut out, handedness);
        writeln!(out).unwrap();
    }
    writeln!(
        out,
        "seen: no area, mirrored, not mirrored, no tangent, not a number, no bitangent: \
         {no_area} {mirrored} {unmirrored} {no_tangent} {not_number} {no_bitangent}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
