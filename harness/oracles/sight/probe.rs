//! Rust side of the sight oracle; check.py copies it into a copy of the
//! workspace as `render/examples/sight_probe.rs`. Same input and output as
//! driver.c, with the row of visibility taken as collision gives it.
use std::{env, fs};

use formats::bsp::Bsp;
use render::Sight;

fn int(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let file = fs::read(&args[1]).unwrap();
    let map = Bsp::open(&file).unwrap();
    let sight = Sight::new(&map).unwrap();
    let vis = map.bytes(formats::bsp::Lump::Visibility).unwrap();
    // CM_ClusterPVS, as rust/collision answers it.
    let filler = vec![0xFF; sight.row_bytes().max(1)];
    let row = |cluster: i32| -> &[u8] {
        if vis.len() < 8 {
            return &filler;
        }
        let (clusters, bytes) = (int(vis, 0), int(vis, 4) as usize);
        let data = &vis[8..];
        if cluster < 0 || cluster >= clusters { &data[..] } else { &data[cluster as usize * bytes..] }
    };
    let points = fs::read(&args[2]).unwrap();
    let mut out = String::new();
    for pair in points.chunks_exact(24) {
        let f = |i: usize| f32::from_le_bytes(pair[i * 4..i * 4 + 4].try_into().unwrap());
        let (p1, p2) = ([f(0), f(1), f(2)], [f(3), f(4), f(5)]);
        let (c1, c2) = (sight.cluster(p1), sight.cluster(p2));
        let seen = &row(c1)[..sight.row_bytes().min(row(c1).len())];
        out += &format!("{c1} {c2} {}\n", u8::from(sight.sees(seen, p2)));
    }
    print!("{out}");
}
