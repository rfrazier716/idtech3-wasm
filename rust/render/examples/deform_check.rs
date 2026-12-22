//! Reads the output of `harness/checks/vertex-deform/driver.c` on stdin and
//! checks `render::Deform` against it. `--fault N` breaks the input of the
//! Rust side on purpose and `--stub` moves nothing, to show the check notices.
use std::collections::HashMap;
use std::io::{self, BufRead};

use render::{Clock, Deform, TABLE_SIZE, Table, Wave};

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
    let mut kinds = [0u32; 3];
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
                let kind: usize = words.next().unwrap().parse().unwrap();
                let func: usize = words.next().unwrap().parse().unwrap();
                let n: usize = words.next().unwrap().parse().unwrap();
                let mut time =
                    f64::from_bits(u64::from_str_radix(words.next().unwrap(), 16).unwrap());
                let scene_ms: i32 = words.next().unwrap().parse().unwrap();
                let hex: Vec<u32> = words
                    .filter(|w| *w != "=")
                    .map(|w| u32::from_str_radix(w, 16).unwrap())
                    .collect();
                let mut p: Vec<f32> = hex[..11].iter().map(|b| f32::from_bits(*b)).collect();
                let mut positions = Vec::new();
                let mut normals = Vec::new();
                let mut st = Vec::new();
                let mut at = 11;
                for _ in 0..n {
                    let f = |i: usize| f32::from_bits(hex[at + i]);
                    positions.push([f(0), f(1), f(2), f(3)]);
                    let h = |i: usize| hex[at + 4 + i] as u16 as i16;
                    normals.push([h(0), h(1), h(2), h(3)]);
                    st.push([f(8), f(9)]);
                    at += 10;
                }
                let want = &hex[at..];
                if fault == 1 {
                    time = f64::from(time as f32);
                }
                if fault == 2 {
                    p.swap(1, 2);
                }
                if fault == 3 {
                    p.swap(5, 6);
                }
                let wave_name = ["", "sin", "square", "triangle", "sawtooth", "inverse"][func];
                let table: &Table = if fault == 4 || kind == 1 {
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
                let deform = match kind {
                    0 => Deform::Wave {
                        wave,
                        spread: if fault == 5 { 0.0 } else { p[4] },
                    },
                    1 => Deform::Bulge {
                        width: p[5],
                        height: p[6],
                        speed: p[7],
                    },
                    _ => Deform::Move {
                        wave,
                        vector: [p[8], p[9], p[10]],
                    },
                };
                let clock = Clock {
                    shader: time,
                    scene_ms: if fault == 6 { scene_ms / 2 } else { scene_ms },
                };
                if fault == 7 {
                    // The packed normals are off by one.
                    for nr in &mut normals {
                        nr[0] = nr[0].saturating_sub(1);
                    }
                }
                if !stub {
                    deform.apply(clock, table, &mut positions, &normals, &st);
                }
                seen += 1;
                kinds[kind] += 1;
                let got: Vec<u32> = positions.iter().flatten().map(|f| f.to_bits()).collect();
                if got != want {
                    wrong += 1;
                    if wrong <= 5 {
                        eprintln!("query {seen} kind {kind}: C {want:08x?}, Rust {got:08x?}");
                    }
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    let cut = if done { "" } else { " (C output cut off)" };
    println!(
        "vertex-deform: {seen} queries (wave {}, bulge {}, move {}), {wrong} differences{cut}",
        kinds[0], kinds[1], kinds[2]
    );
    std::process::exit(i32::from(
        wrong > 0 || seen == 0 || !done || kinds.contains(&0),
    ));
}
