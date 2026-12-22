//! Reads the output of `harness/checks/sky-reach/driver.c` on stdin and checks
//! `render::SkyReach` against it. `--fault N` breaks the Rust side on purpose
//! and `--stub` finds nothing, to show the check notices.
use std::io::{self, BufRead};

use render::SkyReach;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut count, mut covered, mut wrong, mut done) = (0u32, 0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let (input, want) = match line.split_once(" = ") {
            Some(parts) => parts,
            None => {
                done |= line == "done";
                continue;
            }
        };
        let mut words = input.split_whitespace().skip(1);
        let verts: usize = words.next().unwrap().parse().unwrap();
        let n: usize = words.next().unwrap().parse().unwrap();
        let mut f = || f32::from_bits(u32::from_str_radix(words.next().unwrap(), 16).unwrap());
        let eye: [f32; 3] = std::array::from_fn(|_| f());
        let xyz: Vec<[f32; 4]> = (0..verts).map(|_| [f(), f(), f(), 1.0]).collect();
        let indexes: Vec<u16> = words.map(|w| u16::from_str_radix(w, 16).unwrap()).collect();
        assert_eq!(indexes.len(), n);
        let want: Vec<u32> = want
            .split_whitespace()
            .map(|w| u32::from_str_radix(w, 16).unwrap())
            .collect();
        let mut reach = SkyReach::default();
        if !stub {
            let mut eye = eye;
            if fault == 1 {
                eye[2] += 1.0;
            }
            let mut indexes = indexes.clone();
            if fault == 5 {
                indexes.reverse();
            }
            reach.add_batch(eye, &xyz, &indexes);
        }
        if fault == 2 {
            // Sides numbered the wrong way round.
            for r in reach.mins.iter_mut().chain(reach.maxs.iter_mut()) {
                r.swap(0, 1);
            }
        }
        if fault == 3 {
            // s and t swapped.
            reach.mins.swap(0, 1);
            reach.maxs.swap(0, 1);
        }
        if fault == 4 {
            // A side nothing reaches reported as zero.
            for (lo, hi) in reach.mins.iter_mut().zip(reach.maxs.iter_mut()) {
                for (a, b) in lo.iter_mut().zip(hi.iter_mut()) {
                    if *a == 9999.0 {
                        *a = 0.0;
                        *b = 0.0;
                    }
                }
            }
        }
        let got: Vec<u32> = (0..6)
            .flat_map(|i| {
                [
                    reach.mins[0][i],
                    reach.mins[1][i],
                    reach.maxs[0][i],
                    reach.maxs[1][i],
                ]
            })
            .map(f32::to_bits)
            .collect();
        count += 1;
        covered += u32::from(
            want.iter()
                .any(|&b| f32::from_bits(b) != 9999.0 && f32::from_bits(b) != -9999.0),
        );
        if got != want {
            if wrong < 3 {
                eprintln!("soup {count}: differs\n  got  {got:08x?}\n  want {want:08x?}");
            }
            wrong += 1;
        }
    }
    println!("{count} soups ({covered} reaching a side), {wrong} differences");
    if !done || covered == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
