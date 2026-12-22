//! Reads the output of `harness/checks/quad-batch/driver.c` on stdin and
//! checks `render::Batch::stamp` and `render::Batch::fan` against it.
//! `--fault N` breaks the Rust side on purpose and `--stub` writes nothing, to
//! show the check notices.
use std::io::{self, BufRead};

use render::{Batch, PolyVertex, Quad};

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
    /// The batch over the new geometry: `n` vertices, `m` indexes. A quad
    /// leaves tangent and light direction alone, a polygon everything but
    /// position, picture coordinates and color: those columns are not handed
    /// over, as in the product.
    fn batch(&mut self, first: u32, n: usize, m: usize, quad: bool) -> Batch<'_> {
        let nq = if quad { n } else { 0 };
        Batch {
            first,
            indexes: &mut self.indexes[..m],
            positions: &mut self.positions[..n],
            normals: &mut self.normals[..nq],
            tangents: &mut self.tangents[..0],
            st: &mut self.st[..n],
            lightmap: &mut self.lightmap[..nq],
            colors: &mut self.colors[..n],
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

fn three(w: &mut impl FnMut() -> u32) -> [f32; 3] {
    std::array::from_fn(|_| f32::from_bits(w()))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut quads, mut polys, mut short, mut wrapped) = (0u32, 0u32, 0u32, 0u32);
    let (mut wrong, mut done) = (0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut head = line.split_whitespace();
        let kind = head.next();
        if kind == Some("done") {
            done = true;
            continue;
        }
        let quad = match kind {
            Some("s") => true,
            Some("f") => false,
            _ => continue,
        };
        let mut first: u32 = head.next().unwrap().parse().unwrap();
        let n: usize = if quad {
            4
        } else {
            head.next().unwrap().parse().unwrap()
        };
        let m = if quad { 6 } else { 3 * n.saturating_sub(2) };
        let mut words = head
            .filter(|w| *w != ":" && *w != "=")
            .map(|w| u32::from_str_radix(w, 16).unwrap());
        let mut w = || words.next().unwrap();
        let (mut stamp, mut corners) = (Quad::default(), Vec::new());
        if quad {
            stamp.origin = three(&mut w);
            stamp.left = three(&mut w);
            stamp.up = three(&mut w);
            stamp.color = std::array::from_fn(|_| f32::from_bits(w()));
            let st: [f32; 4] = std::array::from_fn(|_| f32::from_bits(w()));
            stamp.st = [[st[0], st[1]], [st[2], st[3]]];
            stamp.facing = three(&mut w);
            quads += 1;
        } else {
            corners = (0..n)
                .map(|_| PolyVertex {
                    position: three(&mut w),
                    st: std::array::from_fn(|_| f32::from_bits(w())),
                    modulate: std::array::from_fn(|_| w() as u8),
                })
                .collect();
            polys += 1;
            short += u32::from(n < 3);
        }
        let mut tail = read_tail(&mut words, n, m);
        let want = read_tail(&mut words, n, m);
        if first as usize + n > 65536 && m > 0 {
            wrapped += 1;
        }
        if !stub {
            match fault {
                3 if quad => stamp.facing = stamp.facing.map(|f| -f),
                5 if !quad => first += 1,
                _ => {}
            }
            let mut batch = tail.batch(first, n, m, quad);
            if quad {
                batch.stamp(&stamp);
            } else {
                batch.fan(&corners);
            }
            match fault {
                1 if quad => tail.positions[..4].iter_mut().for_each(|p| p[3] += 1.0),
                2 if quad => tail.indexes.swap(2, 5),
                4 if !quad => {
                    for (c, v) in tail.colors.iter_mut().zip(&corners) {
                        *c = v.modulate.map(|b| u16::from(b) << 8);
                    }
                }
                6 if quad => tail.colors[..4].fill(stamp.color.map(|c| (c * 65535.0) as u16)),
                7 if quad => {
                    const SIDES: [(f32, f32); 4] =
                        [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
                    for (p, (l, u)) in tail.positions.iter_mut().zip(SIDES) {
                        for a in 0..3 {
                            p[a] = stamp.origin[a] + (l * stamp.left[a] + u * stamp.up[a]);
                        }
                    }
                }
                _ => {}
            }
        }
        if bits(&tail) != bits(&want) {
            if wrong < 3 {
                eprintln!(
                    "{} first {first} n {n}: differs",
                    if quad { "quad" } else { "polygon" }
                );
            }
            wrong += 1;
        }
    }
    println!(
        "{quads} quads, {polys} polygons ({short} without a triangle), {wrapped} across the index wrap, {wrong} differences"
    );
    if !done || quads == 0 || polys == 0 || short == 0 || wrapped == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
