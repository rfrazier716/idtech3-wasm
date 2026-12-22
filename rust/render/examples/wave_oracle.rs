//! Reads the output of `harness/oracles/wave-glow/driver.c` on stdin and
//! checks `render::Motion` against it. `--fault N` breaks the input of the
//! Rust side on purpose and `--stub` answers zeros, to show the check notices.
use std::collections::HashMap;
use std::io::{self, BufRead};

use render::{TABLE_SIZE, Table, Wave};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let mut tables: HashMap<String, Box<Table>> = HashMap::new();
    let (mut seen, mut wrong, mut done) = (0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("table") => {
                let name = words.next().unwrap().to_string();
                let mut t = Box::new([0.0f32; TABLE_SIZE]);
                for (v, w) in t.iter_mut().zip(words) {
                    *v = f32::from_bits(u32::from_str_radix(w, 16).unwrap());
                }
                tables.insert(name, t);
            }
            Some("q") => {
                let kind: u32 = words.next().unwrap().parse().unwrap();
                let func: usize = words.next().unwrap().parse().unwrap();
                let hex: Vec<u64> = words.map(|w| u64::from_str_radix(w, 16).unwrap()).collect();
                let mut time = f64::from_bits(hex[0]);
                let mut p: Vec<f32> = hex[1..7]
                    .iter()
                    .map(|b| f32::from_bits(*b as u32))
                    .collect();
                let want = hex[7] as u32;
                if fault == 1 {
                    time = f64::from(time as f32);
                }
                if fault == 3 {
                    p.swap(1, 2);
                }
                if fault == 4 {
                    p.swap(0, 1);
                }
                if fault == 2 {
                    p[4] = 1.0;
                }
                let wave_name = ["", "sin", "square", "triangle", "sawtooth", "inverse"][func];
                let table: &Table = if fault == 5 {
                    &tables["sin"]
                } else {
                    &tables[wave_name]
                };
                let wave = Wave {
                    base: p[0],
                    amplitude: p[1],
                    phase: p[2],
                    frequency: p[3],
                };
                let got = if stub {
                    0.0
                } else {
                    match kind {
                        0 => wave.raw(time, table),
                        1 if fault == 7 => wave.raw(time, table),
                        1 => wave.alpha(time, table),
                        _ if fault == 8 => wave.alpha(time, table),
                        _ => wave.glow(time, table, p[4]),
                    }
                };
                seen += 1;
                let got = got.to_bits();
                // The C divisor may be zero: infinities and NaNs compare by bits too.
                if got != want {
                    wrong += 1;
                    if wrong <= 5 {
                        eprintln!("query {seen} kind {kind}: C {want:08x}, Rust {got:08x}");
                    }
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    let cut = if done { "" } else { " (C output cut off)" };
    println!("wave-glow: {seen} queries, {wrong} differences{cut}");
    std::process::exit(i32::from(wrong > 0 || seen == 0 || !done));
}
