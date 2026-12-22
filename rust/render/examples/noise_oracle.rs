//! Reads the output of `harness/oracles/noise-field/driver.c` on stdin and
//! checks `render::Noise` against it. `--fault N` breaks the Rust side on
//! purpose, to show the check notices.
use std::io::{self, BufRead};

use render::Noise;

fn main() {
    let fault: u32 = std::env::args()
        .skip_while(|a| a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let mut rand_max = 0;
    let mut draws = [0i32; 512];
    let mut noise = None;
    let (mut seen, mut wrong, mut done) = (0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("rand_max") => rand_max = words.next().unwrap().parse().unwrap(),
            Some("draws") => {
                for (d, w) in draws.iter_mut().zip(words) {
                    *d = w.parse().unwrap();
                }
                if fault == 1 {
                    draws.swap(0, 1);
                }
                let max = if fault == 2 { rand_max / 2 } else { rand_max };
                noise = Some(Noise::new(&draws, max));
            }
            Some("q") => {
                let hex: Vec<u64> = words.map(|w| u64::from_str_radix(w, 16).unwrap()).collect();
                let f = |i: usize| f32::from_bits(hex[i] as u32);
                let (mut x, mut t) = (f(0), f64::from_bits(hex[3]));
                if fault == 3 {
                    x += 1e-3;
                }
                if fault == 4 {
                    t = (t as i64) as f64; // truncates toward zero, not floor
                }
                let got = noise.as_ref().unwrap().get(x, f(1), f(2), t).to_bits();
                seen += 1;
                if u64::from(got) != hex[4] {
                    wrong += 1;
                    if wrong <= 5 {
                        eprintln!("query {seen}: C {:08x}, Rust {got:08x}", hex[4]);
                    }
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    let cut = if done { "" } else { " (C output cut off)" };
    println!("noise-field: {seen} queries, {wrong} differences{cut}");
    std::process::exit(i32::from(wrong > 0 || seen == 0 || !done));
}
