//! Reads the output of `harness/checks/beam-batch/driver.c` on stdin and
//! checks `render::Ribbon`, `render::Rings`, `Batch::ribbon` and
//! `Batch::ring` against it, doing what the glue in `tr_surface.c` does.
//! `--fault N` breaks the Rust side on purpose and `--stub` writes nothing, to
//! show the check notices.
use std::io::{self, BufRead};

use render::{Batch, Ribbon, Rings};

#[derive(Clone, Debug)]
struct Tail {
    indexes: Vec<u16>,
    positions: Vec<[f32; 4]>,
    st: Vec<[f32; 2]>,
    colors: Vec<[u16; 4]>,
}

impl Tail {
    /// The batch over piece `i` (four vertices, six indexes).
    fn piece(&mut self, first: u32, i: usize) -> Batch<'_> {
        let (v, x) = (4 * i, 6 * i);
        Batch {
            first: first + v as u32,
            indexes: &mut self.indexes[x..x + 6],
            positions: &mut self.positions[v..v + 4],
            normals: &mut [],
            tangents: &mut [],
            st: &mut self.st[v..v + 4],
            lightmap: &mut [],
            colors: &mut self.colors[v..v + 4],
            light_directions: &mut [],
        }
    }
}

/// Floats by bit pattern (signed zeros matter); every not-a-number alike.
fn bits(t: &Tail) -> Vec<u32> {
    let f = |f: &f32| if f.is_nan() { u32::MAX } else { f.to_bits() };
    let mut out: Vec<u32> = t.indexes.iter().map(|&i| u32::from(i)).collect();
    for v in 0..t.positions.len() {
        out.extend(t.positions[v].iter().map(f));
        out.extend(t.st[v].iter().map(f));
        out.extend(t.colors[v].iter().map(|&w| u32::from(w)));
    }
    out
}

fn read_tail(w: &mut impl FnMut() -> u32, n: usize, m: usize) -> Tail {
    let indexes = (0..=m).map(|_| w() as u16).collect();
    let mut t = Tail {
        indexes,
        positions: vec![],
        st: vec![],
        colors: vec![],
    };
    for _ in 0..=n {
        t.positions
            .push(std::array::from_fn(|_| f32::from_bits(w())));
        t.st.push(std::array::from_fn(|_| f32::from_bits(w())));
        t.colors.push(std::array::from_fn(|_| w() as u16));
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
    let mut seen = [0u32; 3];
    let (mut wrapped, mut empty, mut many, mut wrong, mut done) = (0u32, 0u32, 0u32, 0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut head = line.split_whitespace();
        let kind = match head.next() {
            Some("done") => {
                done = true;
                continue;
            }
            Some("c") => 0,
            Some("l") => 1,
            Some("r") => 2,
            _ => continue,
        };
        let mut num = || head.next().unwrap().parse::<i64>().unwrap();
        let (first, ring_width, core_width, pieces) =
            (num() as u32, num() as i32, num() as i32, num() as usize);
        let mut words = head
            .filter(|w| *w != ":" && *w != "=")
            .map(|w| u32::from_str_radix(w, 16).unwrap());
        let mut w = || words.next().unwrap();
        let spacing = f32::from_bits(w());
        let mut three = || -> [f32; 3] { std::array::from_fn(|_| f32::from_bits(w())) };
        let (old, origin, eye) = (three(), three(), three());
        let rgba: [u8; 4] = std::array::from_fn(|_| w() as u8);
        let rgb = [rgba[0], rgba[1], rgba[2]];
        let (n, m) = (4 * pieces, 6 * pieces);
        let mut tail = read_tail(&mut w, n, m);
        let want = read_tail(&mut w, n, m);
        seen[kind] += 1;
        wrapped += u32::from(first as usize + n > 65536);
        empty += u32::from(old == origin);
        many += u32::from(pieces > 20);
        let first = if fault == 7 { first + 1 } else { first };
        if !stub {
            if kind == 2 {
                let mut rings = Rings::along(old, origin, spacing, ring_width);
                let start = rings;
                let mut i = 0;
                while rings.left > 0 && i < pieces {
                    if fault == 5 {
                        let k = i as f32;
                        rings.corners = start.corners.map(|c| {
                            [
                                c[0] + rings.step[0] * k,
                                c[1] + rings.step[1] * k,
                                c[2] + rings.step[2] * k,
                            ]
                        });
                    }
                    let mut batch = tail.piece(first, i);
                    batch.ring(&mut rings, rgb);
                    if fault == 6 {
                        batch.indexes.swap(2, 5);
                    }
                    i += 1;
                }
                if rings.left != 0 || i != pieces {
                    eprintln!("rings: {} drawn, {} left, C drew {pieces}", i, rings.left);
                    wrong += 1;
                }
            } else {
                let (start, end, strands, width) = match (kind, fault) {
                    (0, _) => (old, origin, 1, core_width as f32),
                    (_, 8) => (old, origin, 4, 8.0),
                    _ => (origin, old, 4, 8.0),
                };
                let mut beam = Ribbon::facing(start, end, eye);
                if fault == 3 && beam.length != 0.0 {
                    beam.length += 0.5;
                }
                let base = beam;
                for (i, mut strand) in beam.strands().take(strands).enumerate() {
                    if fault == 4 {
                        strand = base;
                    }
                    let mut batch = tail.piece(first, i);
                    batch.ribbon(&strand, width, rgb);
                    if fault == 1 {
                        batch.colors[0][..3].copy_from_slice(&rgb.map(|c| u16::from(c) * 257));
                    }
                }
            }
            if fault == 2 {
                tail.colors[..n]
                    .iter_mut()
                    .for_each(|c| c[3] = u16::from(rgba[3]) * 257);
            }
        }
        if bits(&tail) != bits(&want) {
            if wrong < 3 {
                eprintln!(
                    "{} first {first} pieces {pieces}: differs",
                    ["core", "bolt", "rings"][kind]
                );
            }
            wrong += 1;
        }
    }
    println!(
        "{} cores, {} bolts, {} ring sets ({many} of over 20 discs), {empty} of no length, {wrapped} across the index wrap, {wrong} differences",
        seen[0], seen[1], seen[2]
    );
    if !done || seen.contains(&0) || many == 0 || empty == 0 || wrapped == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
