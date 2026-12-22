//! Reads the output of `harness/checks/text-deform/driver.c` on stdin and
//! checks `render::Lettering` against it. `--fault N` breaks the Rust side on
//! purpose and `--stub` draws nothing, to show the check notices.
use std::io::{self, BufRead};

use render::{Glyph, Lettering};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut count, mut glyphs_seen, mut high, mut wrong, mut done) =
        (0u32, 0u32, 0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("done") => {
                done = true;
                continue;
            }
            Some("q") => {}
            _ => continue,
        }
        let mut hex = || u32::from_str_radix(words.next().unwrap(), 16).unwrap();
        let corners: [[f32; 3]; 4] =
            std::array::from_fn(|_| std::array::from_fn(|_| f32::from_bits(hex())));
        let normal: [f32; 3] = std::array::from_fn(|_| f32::from_bits(hex()));
        let length: usize = words.next().unwrap().parse().unwrap();
        let mut text: Vec<u8> = (0..length)
            .map(|_| u8::from_str_radix(words.next().unwrap(), 16).unwrap())
            .collect();
        let want: Vec<u32> = words
            .filter(|w| *w != "=")
            .map(|w| u32::from_str_radix(w, 16).unwrap())
            .collect();
        count += 1;
        high += u32::from(text.iter().any(|&b| b >= 0x80));
        if fault == 2 {
            // Spaces drawn as characters.
            text.iter_mut()
                .filter(|b| **b == b' ')
                .for_each(|b| *b = b'!');
        }
        let normal = if fault == 5 {
            normal.map(|x| -x)
        } else {
            normal
        };
        let row = Lettering::new(&corners, normal, length);
        let glyphs: Vec<Glyph> = if stub {
            Vec::new()
        } else {
            row.glyphs(&text).collect()
        };
        let mut got = Vec::new();
        for (n, glyph) in glyphs.iter().enumerate() {
            let mut g = *glyph;
            match fault {
                // Places computed from the first one instead of stepped along.
                1 if n > 0 => {
                    let step = g.left.map(|x| x * -2.0 * n as f32);
                    let first = glyphs[0].centre;
                    g.centre = std::array::from_fn(|k| first[k] + step[k]);
                }
                3 => g.cell = [[g.cell[0][1], g.cell[0][0]], [g.cell[1][1], g.cell[1][0]]],
                4 => g.up = g.up.map(|x| x * 2.0),
                // Bytes read as signed characters.
                6 => {
                    let b = text.iter().filter(|b| **b != b' ').nth(n).copied().unwrap() as i8;
                    let t = f32::from(b >> 4) * 0.0625;
                    g.cell[0][1] = t;
                    g.cell[1][1] = t + 0.0625;
                }
                _ => {}
            }
            got.extend(
                g.centre
                    .iter()
                    .chain(&g.left)
                    .chain(&g.up)
                    .map(|x| x.to_bits()),
            );
            got.extend([1.0f32; 4].map(f32::to_bits));
            got.extend(g.cell.as_flattened().iter().map(|x| x.to_bits()));
        }
        glyphs_seen += glyphs.len() as u32;
        if got != want {
            if wrong < 3 {
                eprintln!("sign {count}: differs\n  got  {got:08x?}\n  want {want:08x?}");
            }
            wrong += 1;
        }
    }
    println!(
        "{count} signs ({glyphs_seen} characters, {high} with high bytes), {wrong} differences"
    );
    if !done || glyphs_seen == 0 || high == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
