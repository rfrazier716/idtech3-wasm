//! Reads the output of `harness/checks/sky-point/driver.c` on stdin and checks
//! `render::SkyPoint` against it. `--fault N` breaks the Rust side on purpose
//! and `--stub` finds nothing, to show the check notices.
use std::io::{self, BufRead};

use render::SkyPoint;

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
        let mut words = input.split_whitespace().skip(1);
        let side: usize = words.next().unwrap().parse().unwrap();
        let with_st = words.next().unwrap() == "1";
        let mut f = || f32::from_bits(u32::from_str_radix(words.next().unwrap(), 16).unwrap());
        let (mut s, t, z_far, lo, hi) = (f(), f(), f(), f(), f());
        let want: Vec<u32> = want
            .split_whitespace()
            .map(|w| u32::from_str_radix(w, 16).unwrap())
            .collect();
        let mut got = Vec::new();
        if !stub {
            if fault == 1 {
                s = -s;
            }
            let edge = if fault == 4 { (0.0, 1.0) } else { (lo, hi) };
            let mut p = SkyPoint::at(side, s, t, z_far, edge);
            match fault {
                2 => p.xyz.swap(0, 1),
                3 => p.st[1] = 1.0 - p.st[1],
                5 => p.xyz = p.xyz.map(|v| v * 1.0001),
                _ => {}
            }
            got.extend(p.xyz.map(f32::to_bits));
            if with_st {
                got.extend(p.st.map(f32::to_bits));
            }
        }
        count += 1;
        if got != want {
            if wrong < 3 {
                eprintln!("point {count}: differs\n  got  {got:08x?}\n  want {want:08x?}");
            }
            wrong += 1;
        }
    }
    println!("{count} points, {wrong} differences");
    if !done || count == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
