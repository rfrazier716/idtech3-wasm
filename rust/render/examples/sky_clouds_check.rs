//! Reads the output of `harness/checks/sky-clouds/driver.c` on stdin and
//! checks `SkyReach::clouds` against it. `--fault N` breaks the Rust side on
//! purpose and `--stub` puts nothing in, to show the check notices.
use std::io::{self, BufRead};

use render::{CloudBatch, CloudCoords, SKY_GRID, SkyReach};

const MAX_VERTEXES: usize = 1000;

fn hex(w: &str) -> u32 {
    u32::from_str_radix(w, 16).unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let mut coords: CloudCoords = [[[[0.0; 2]; SKY_GRID]; SKY_GRID]; 6];
    let (mut count, mut wrong, mut done) = (0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if let Some(table) = line.strip_prefix("c ") {
            let flat = coords
                .as_flattened_mut()
                .as_flattened_mut()
                .as_flattened_mut();
            for (c, w) in flat.iter_mut().zip(table.split_whitespace()) {
                *c = f32::from_bits(hex(w));
            }
            continue;
        }
        let Some((input, want)) = line.split_once(" = ") else {
            done |= line == "done";
            continue;
        };
        let mut words = input.split_whitespace().skip(1);
        let mut int = || words.next().unwrap().parse::<usize>().unwrap();
        let (stage, v0, n0) = (int(), int(), int());
        let floats: Vec<f32> = words.map(|w| f32::from_bits(hex(w))).collect();
        let mut eye = [floats[0], floats[1], floats[2]];
        let z_far = floats[3];
        let r = &floats[4..28];
        let mut sky = SkyReach {
            mins: [r[0..6].try_into().unwrap(), r[6..12].try_into().unwrap()],
            maxs: [r[12..18].try_into().unwrap(), r[18..24].try_into().unwrap()],
        };
        let before = sky;
        let mut got = String::new();
        if !stub {
            if fault == 3 {
                eye = [0.0; 3];
            }
            let room = MAX_VERTEXES - v0 + usize::from(fault == 5);
            let mut positions = vec![[0.0f32; 4]; room];
            let mut st = vec![[0.0f32; 2]; room];
            let mut indexes = vec![0u16; 6 * MAX_VERTEXES - n0];
            let mut batch = CloudBatch {
                first: v0 as u32,
                room,
                positions: &mut positions,
                st: &mut st,
                indexes: &mut indexes,
            };
            match sky.clouds(&coords, eye, z_far, stage == 0, &mut batch) {
                Err(_) => got.push_str("error"),
                Ok((v, n)) => {
                    if fault == 1 {
                        sky = before;
                    }
                    if fault == 2 && n >= 6 {
                        indexes.swap(n - 1, n - 2);
                    }
                    if fault == 4 && v > 0 {
                        st[v - 1].swap(0, 1);
                    }
                    got.push_str(&format!("{v} {n}"));
                    for x in sky.mins.iter().chain(&sky.maxs).flatten() {
                        got.push_str(&format!(" {:08x}", x.to_bits()));
                    }
                    for (p, c) in positions[..v].iter().zip(&st[..v]) {
                        for x in p[..3].iter().chain(c) {
                            got.push_str(&format!(" {:08x}", x.to_bits()));
                        }
                    }
                    for i in &indexes[..n] {
                        got.push_str(&format!(" {i}"));
                    }
                }
            }
        }
        count += 1;
        if got != want {
            if wrong < 3 {
                eprintln!("layer {count}: differs\n  got  {got:.200}\n  want {want:.200}");
            }
            wrong += 1;
        }
    }
    println!("{count} layers, {wrong} differences");
    if !done || count == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
