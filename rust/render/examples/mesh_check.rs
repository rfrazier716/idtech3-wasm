//! Reads the output of `harness/checks/mesh-batch/driver.c` on stdin and
//! checks `render::Batch::mesh` against it.
//! `--fault N` breaks the Rust side on purpose and `--stub` writes nothing, to
//! show the check notices.
use std::io::{self, BufRead};

use render::{Batch, MeshVertex};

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

impl Tail {
    /// The batch over the new geometry: `n` vertices, `m` indexes. Lightmap
    /// coordinates, color and light direction are not handed over, as in the
    /// product.
    fn batch(&mut self, first: u32, n: usize, m: usize) -> Batch<'_> {
        Batch {
            first,
            indexes: &mut self.indexes[..m],
            positions: &mut self.positions[..n],
            normals: &mut self.normals[..n],
            tangents: &mut self.tangents[..n],
            st: &mut self.st[..n],
            lightmap: &mut self.lightmap[..0],
            colors: &mut self.colors[..0],
            light_directions: &mut self.light_directions[..0],
        }
    }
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

fn vertex(w: &mut impl FnMut() -> u32) -> MeshVertex {
    MeshVertex {
        position: std::array::from_fn(|_| f32::from_bits(w())),
        normal: std::array::from_fn(|_| w() as u16 as i16),
        tangent: std::array::from_fn(|_| w() as u16 as i16),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut blended, mut copied, mut wrapped) = (0u32, 0u32, 0u32);
    let (mut wrong, mut done) = (0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut head = line.split_whitespace();
        match head.next() {
            Some("done") => {
                done = true;
                continue;
            }
            Some("m") => {}
            _ => continue,
        }
        let mut num = || head.next().unwrap().to_string();
        let first: u32 = num().parse().unwrap();
        let n: usize = num().parse().unwrap();
        let m: usize = num().parse().unwrap();
        let blend = num() == "1";
        let backlerp = f32::from_bits(u32::from_str_radix(&num(), 16).unwrap());
        let mut words = head
            .filter(|w| *w != ":" && *w != "=")
            .map(|w| u32::from_str_radix(w, 16).unwrap());
        let mut w = || words.next().unwrap();
        let new: Vec<MeshVertex> = (0..n).map(|_| vertex(&mut w)).collect();
        let old: Vec<MeshVertex> = (0..n).map(|_| vertex(&mut w)).collect();
        let st: Vec<[f32; 2]> = (0..n)
            .map(|_| std::array::from_fn(|_| f32::from_bits(w())))
            .collect();
        let indexes: Vec<u16> = (0..m).map(|_| w() as u16).collect();
        let mut tail = read_tail(&mut words, n, m);
        let want = read_tail(&mut words, n, m);
        if blend {
            blended += 1;
        } else {
            copied += 1;
        }
        if first as usize + n > 65536 && m > 0 {
            wrapped += 1;
        }
        if !stub {
            let mut backlerp = backlerp;
            if fault == 4 {
                backlerp = backlerp.min(0.999);
            }
            tail.batch(first, n, m)
                .mesh(&new, blend.then_some(&old[..]), backlerp, &st, &indexes);
            match fault {
                1 => tail.positions[..n].iter_mut().for_each(|p| p[3] += 1.0),
                2 if blend => tail.normals[..n].iter_mut().for_each(|v| v[3] = 1),
                3 if blend => tail.tangents[..n].iter_mut().for_each(|v| v[3] = 0),
                5 if blend => {
                    for (p, (a, b)) in tail.positions.iter_mut().zip(new.iter().zip(&old)) {
                        p[0] = a.position[0] + (b.position[0] - a.position[0]) * backlerp;
                    }
                }
                6 => tail.st[..n].iter_mut().for_each(|s| s.swap(0, 1)),
                _ => {}
            }
        }
        if bits(&tail) != bits(&want) {
            if wrong < 3 {
                eprintln!("first {first} n {n} m {m} blend {blend}: differs");
            }
            wrong += 1;
        }
    }
    println!(
        "{blended} blended surfaces, {copied} copied, {wrapped} across the index wrap, {wrong} differences"
    );
    if !done || blended == 0 || copied == 0 || wrapped == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
