//! Rust arm for the entity-placement check (E5 re-root): calls
//! rust/render `Entity::seen_from` natively and applies the C shim's
//! copy of the position and axes and its sprite case (a sprite takes
//! the world's orientation, whose fields the driver leaves zero but
//! for the model matrix). Case generation mirrors driver.c exactly
//! (same LCG, same branches, same seen counters) so both arms print
//! identical lines: the whole orientation as concatenated hex bits
//! with any NaN written as the same token. Faults 1-10 mirror
//! faults.c and apply only to models, as the old wrapper was only
//! called for them; fault 11 is the does-nothing library from
//! stub.c (matrices and viewer zero, position and axes still copied).
//!
//! usage: drive FAULT CASES

use render::Entity;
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(200000);
    let mut rng = Rng {
        state: 0x9e37_79b9_7f4a_7c15,
    };
    let (mut scaled_count, mut odds, mut not_models) = (0, 0, 0);
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut line = String::with_capacity(512);
    for c in 0..cases {
        let k = rng.next32();
        let model = k % 32 != 0;
        not_models += i32::from(!model);
        let mut origin = [0.0f32; 3];
        for x in &mut origin {
            *x = rng.range(-4000.0, 4000.0);
        }
        let mut axes = [[0.0f32; 3]; 3];
        for i in 0..9 {
            axes[i / 3][i % 3] = rng.range(-1.0, 1.0);
        }
        let mut scaled = false;
        if (k >> 5) % 4 == 0 {
            // scaled models
            scaled = true;
            scaled_count += 1;
            if (k >> 7) % 8 == 0 {
                axes[0] = [0.0; 3];
            } else {
                // VectorScale is a macro that evaluates its scale
                // argument once per component, so driver.c draws a
                // fresh scale for each of the three.
                for x in &mut axes[0] {
                    *x *= rng.range(0.1, 8.0);
                }
            }
        }
        if (k >> 10) % 4 == 0 {
            // the axes of a real model: unit and apart
            axes = [[0.0; 3]; 3];
            let i = (rng.next32() % 3) as usize;
            axes[0][i] = 1.0;
            let j = if rng.next32() % 2 != 0 { 1 } else { 2 };
            axes[1][j] = 1.0;
            axes[2][0] = 1.0;
        }
        let mut world_matrix = [0.0f32; 16];
        for x in &mut world_matrix {
            *x = rng.range(-4.0, 4.0);
        }
        let mut eye = [0.0f32; 3];
        for x in &mut eye {
            *x = rng.range(-4000.0, 4000.0);
        }
        if (k >> 12) % 64 == 0 {
            odds += 1;
            // driver.c draws the odd value before its index.
            match rng.next32() % 4 {
                0 => {
                    let value = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    origin[i] = value;
                }
                1 => {
                    let value = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    let j = (rng.next32() % 3) as usize;
                    axes[i][j] = value;
                }
                2 => {
                    let value = rng.odd();
                    let i = (rng.next32() % 16) as usize;
                    world_matrix[i] = value;
                }
                _ => {
                    let value = rng.odd();
                    let i = (rng.next32() % 3) as usize;
                    eye[i] = value;
                }
            }
        }
        // The orientation in struct order: origin, axis, viewOrigin,
        // modelMatrix, transformMatrix.
        let mut answer = [0.0f32; 47];
        if !model {
            // The sprite case: the world's orientation. The driver
            // zeroes the view but for world.modelMatrix and or.origin,
            // so only the model matrix is nonzero here.
            answer[15..31].copy_from_slice(&world_matrix);
        } else {
            answer[0..3].copy_from_slice(&origin);
            for (i, row) in axes.iter().enumerate() {
                answer[3 + i * 3..6 + i * 3].copy_from_slice(row);
            }
            // Faults 1-5 spoil an input, as faults.c does. The copied
            // position and axes above stay as generated.
            let mut p = origin;
            let mut a = axes;
            let mut w = world_matrix;
            let mut e = eye;
            let mut scaled = scaled;
            if fault == 1 {
                scaled = !scaled; // scale judged the wrong way
            }
            if fault == 2 {
                let t = a[0][1];
                a[0][1] = a[1][0];
                a[1][0] = t; // axes partly transposed
            }
            if fault == 3 {
                w.swap(1, 4); // view matrix partly transposed
            }
            if fault == 4 {
                p = [0.0; 3]; // origin ignored
            }
            if fault == 5 {
                e = [0.0; 3]; // viewer taken at the origin
            }
            let (mut to_eye, mut to_world, mut viewer) = if fault == 11 {
                ([0.0; 16], [0.0; 16], [0.0; 3])
            } else {
                let seat = Entity {
                    origin: p,
                    axes: a,
                    scaled,
                }
                .seen_from(&w, e);
                (seat.to_eye, seat.to_world, seat.viewer)
            };
            // Faults 6-10 spoil an output, as faults.c does.
            if fault == 6 {
                to_eye[15] = 0.0; // last element lost
            }
            if fault == 7 {
                to_world[13] = -to_world[13]; // y of the position flipped
            }
            if fault == 8 {
                viewer[2] = viewer[1]; // z of the viewer wrong
            }
            if fault == 9 {
                // slightly off
                to_eye[12] += 1e-4 * if to_eye[12] != 0.0 { to_eye[12] } else { 1.0 };
            }
            if fault == 10 {
                to_world[3] = 1.0; // bottom row spoiled
            }
            answer[12..15].copy_from_slice(&viewer);
            answer[15..31].copy_from_slice(&to_eye);
            answer[31..47].copy_from_slice(&to_world);
        }
        line.clear();
        let _ = write!(line, "{c} ");
        for x in answer {
            let word = if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() };
            let _ = write!(line, "{word:08x}");
        }
        writeln!(out, "{line}").unwrap();
    }
    writeln!(
        out,
        "scaled, odd values, not models: {scaled_count} {odds} {not_models}"
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
