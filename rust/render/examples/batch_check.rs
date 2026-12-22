//! Reads the output of `harness/checks/surface-batch/driver.c` on stdin and
//! checks `render::Batch::gather` against it. `--fault N` breaks the Rust side
//! on purpose and `--stub` writes nothing, to show the check notices.
use std::io::{self, BufRead};

use render::material::compile::VertexNeeds;
use render::{Batch, SurfaceVertex};

#[derive(Clone, PartialEq, Debug)]
struct Tail {
    indexes: Vec<u16>,
    positions: Vec<[f32; 4]>,
    normals: Vec<[i16; 4]>,
    tangents: Vec<[i16; 4]>,
    st: Vec<[f32; 2]>,
    lightmap: Vec<[f32; 2]>,
    colors: Vec<[u16; 4]>,
    light_directions: Vec<[i16; 4]>,
}

/// Compares floats by bit pattern (signed zeros matter).
fn bits(t: &Tail) -> Vec<u32> {
    let mut out: Vec<u32> = t.indexes.iter().map(|&i| u32::from(i)).collect();
    for v in 0..t.positions.len() {
        out.extend(t.positions[v].iter().map(|f| f.to_bits()));
        out.extend(t.normals[v].iter().map(|&w| u32::from(w as u16)));
        out.extend(t.tangents[v].iter().map(|&w| u32::from(w as u16)));
        out.extend(t.st[v].iter().map(|f| f.to_bits()));
        out.extend(t.lightmap[v].iter().map(|f| f.to_bits()));
        out.extend(t.colors[v].iter().map(|&w| u32::from(w)));
        out.extend(t.light_directions[v].iter().map(|&w| u32::from(w as u16)));
    }
    out
}

fn read_tail(words: &mut impl Iterator<Item = u32>, n: usize, m: usize) -> Tail {
    let mut w = || words.next().unwrap();
    let indexes = (0..=m).map(|_| w() as u16).collect();
    let mut t = Tail {
        indexes,
        positions: vec![],
        normals: vec![],
        tangents: vec![],
        st: vec![],
        lightmap: vec![],
        colors: vec![],
        light_directions: vec![],
    };
    for _ in 0..=n {
        t.positions
            .push(std::array::from_fn(|_| f32::from_bits(w())));
        t.normals.push(std::array::from_fn(|_| w() as u16 as i16));
        t.tangents.push(std::array::from_fn(|_| w() as u16 as i16));
        t.st.push(std::array::from_fn(|_| f32::from_bits(w())));
        t.lightmap
            .push(std::array::from_fn(|_| f32::from_bits(w())));
        t.colors.push(std::array::from_fn(|_| w() as u16));
        t.light_directions
            .push(std::array::from_fn(|_| w() as u16 as i16));
    }
    t
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut seen, mut wrong, mut done, mut wrapped) = (0u32, 0u32, false, 0u32);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut head = line.split_whitespace();
        match head.next() {
            Some("q") => {
                let mut num = || head.next().unwrap().parse::<u32>().unwrap();
                let (mut first, attribs, n, m) = (num(), num(), num() as usize, num() as usize);
                let mut words = head
                    .filter(|w| *w != ":" && *w != "=")
                    .map(|w| u32::from_str_radix(w, 16).unwrap());
                let mut w = || words.next().unwrap();
                let verts: Vec<SurfaceVertex> = (0..n)
                    .map(|_| SurfaceVertex {
                        position: std::array::from_fn(|_| f32::from_bits(w())),
                        st: std::array::from_fn(|_| f32::from_bits(w())),
                        lightmap: std::array::from_fn(|_| f32::from_bits(w())),
                        normal: std::array::from_fn(|_| w() as u16 as i16),
                        tangent: std::array::from_fn(|_| w() as u16 as i16),
                        light_direction: std::array::from_fn(|_| w() as u16 as i16),
                        color: std::array::from_fn(|_| w() as u16),
                    })
                    .collect();
                let indexes: Vec<u16> = (0..m).map(|_| w() as u16).collect();
                let mut tail = read_tail(&mut words, n, m);
                let want = read_tail(&mut words, n, m);
                if indexes.iter().any(|&i| first + u32::from(i) > 65535) {
                    wrapped += 1;
                }
                let mut needs = VertexNeeds::from_bits(attribs);
                let mut verts = verts;
                let mut limit = n;
                match fault {
                    2 => first = first.min(65535 - 120),
                    3 => needs.light_direction = false,
                    4 => verts.iter_mut().for_each(|v| v.tangent = v.normal),
                    5 => first += 1,
                    6 => {
                        limit = n + 1;
                        verts.push(SurfaceVertex::default());
                    }
                    _ => {}
                }
                if !stub {
                    let w_before: Vec<f32> = tail.positions.iter().map(|p| p[3]).collect();
                    Batch {
                        first,
                        indexes: &mut tail.indexes[..m],
                        positions: &mut tail.positions[..limit],
                        normals: &mut tail.normals[..limit],
                        tangents: &mut tail.tangents[..limit],
                        st: &mut tail.st[..limit],
                        lightmap: &mut tail.lightmap[..limit],
                        colors: &mut tail.colors[..limit],
                        light_directions: &mut tail.light_directions[..limit],
                    }
                    .gather(needs, &verts, &indexes);
                    if fault == 1 && needs.position {
                        for (p, w) in tail.positions.iter_mut().zip(w_before).take(n) {
                            p[3] = w + 1.0;
                        }
                    }
                }
                seen += 1;
                if bits(&tail) != bits(&want) {
                    if wrong < 3 {
                        eprintln!("first {first} attribs {attribs:#x} n {n} m {m}: differs");
                    }
                    wrong += 1;
                }
            }
            Some("done") => done = true,
            _ => {}
        }
    }
    println!("{seen} surfaces, {wrapped} across the index wrap, {wrong} differences");
    if !done || seen == 0 || wrapped == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
