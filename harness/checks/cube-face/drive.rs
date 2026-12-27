//! Rust arm for the cube-face check (E5 re-root): calls rust/render
//! `cube_face` natively. Case generation mirrors driver.c exactly
//! (every side from -8 to 15, axes holding a marker first) so both
//! arms print identical lines, as concatenated hex bits. Faults 1-6
//! mirror faults.c; fault 7 is the does-nothing library from stub.c
//! (answers nothing, so the marker stays).
//!
//! usage: drive FAULT ROUNDS

use std::fmt::Write as _;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let rounds: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(1);
    let (mut faces, mut none) = (0, 0);
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut line = String::with_capacity(128);
    for r in 0..rounds {
        for side in -8..16 {
            let mut axes = [0.0f32; 9];
            for (i, x) in axes.iter_mut().enumerate() {
                *x = 100.0 + i as f32 + r as f32;
            }
            let mut asked = side;
            if fault == 1 && asked == 5 {
                asked = 4; // two sides look the same way
            }
            if fault == 2 && asked == 2 {
                asked = 3; // -Y looks along +Y
            }
            let known = if fault == 7 {
                false
            } else {
                match render::cube_face(asked) {
                    Some(face) => {
                        for (i, row) in face.iter().enumerate() {
                            axes[i * 3..i * 3 + 3].copy_from_slice(row);
                        }
                        true
                    }
                    None => false,
                }
            };
            if fault == 3 && known {
                axes.swap(3, 6); // right and up swapped
            }
            if fault == 4 && known && asked == 0 {
                axes[8] = -axes[8]; // up flipped on one side
            }
            if fault == 5 && !known {
                axes = [0.0; 9]; // a missing side is cleared
            }
            if fault == 6 && known && asked == 1 {
                axes[0] = 0.999999; // one step off
            }
            if (0..6).contains(&side) {
                faces += 1;
            } else {
                none += 1;
            }
            line.clear();
            let _ = write!(line, "{r} {side} ");
            for x in axes {
                let word = if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() };
                let _ = write!(line, "{word:08x}");
            }
            writeln!(out, "{line}").unwrap();
        }
    }
    writeln!(out, "sides with a face: {faces}").unwrap();
    writeln!(out, "sides without: {none}").unwrap();
    writeln!(out, "done").unwrap();
}
