//! Reads the output of `harness/checks/sky-cloud-coords/driver.c` on stdin and
//! checks `render::cloud_coords` against it. `--fault N` breaks the Rust side
//! on purpose and `--stub` finds nothing, to show the check notices.
use std::io::{self, BufRead};

use render::cloud_coords;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut count, mut wrong, mut done) = (0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let Some((input, want)) = line.split_once(" = ") else {
            done |= line == "done";
            continue;
        };
        let bits = |w: &str| u32::from_str_radix(w, 16).unwrap();
        let mut height = f32::from_bits(bits(input.split_whitespace().nth(1).unwrap()));
        let want: Vec<u32> = want.split_whitespace().map(bits).collect();
        let mut got = Vec::new();
        if !stub {
            if fault == 1 {
                height += 1.0;
            }
            let mut table = cloud_coords(height, f64::sqrt, f64::acos);
            for side in table.iter_mut() {
                for row in side.iter_mut() {
                    for cell in row.iter_mut() {
                        match fault {
                            2 => cell.swap(0, 1),
                            3 => cell[1] = std::f32::consts::PI - cell[1],
                            4 => *cell = cell.map(|v| v * 1.000_001),
                            _ => {}
                        }
                    }
                    if fault == 5 {
                        row.reverse();
                    }
                }
            }
            got.extend(
                table
                    .iter()
                    .flatten()
                    .flatten()
                    .flatten()
                    .map(|v| v.to_bits()),
            );
        }
        count += 1;
        if got != want {
            if wrong < 3 {
                eprintln!(
                    "height {count}: differs ({} vs {} values)",
                    got.len(),
                    want.len()
                );
            }
            wrong += 1;
        }
    }
    println!("{count} cloud tables, {wrong} differences");
    if !done || count == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
