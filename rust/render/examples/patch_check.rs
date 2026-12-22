//! Reads the output of `harness/checks/patch-batch/driver.c` on stdin and
//! checks `render::CurveView::allowed_error`, `render::lines_kept` and
//! `render::Batch::grid` against it.
//! `--fault N` breaks the Rust side on purpose and `--stub` writes nothing, to
//! show the check notices.
use std::io::{self, BufRead};

use render::material::compile::VertexNeeds;
use render::{Batch, CurveView, SurfaceVertex, lines_kept};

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
    fn batch(&mut self, first: u32, n: usize, m: usize) -> Batch<'_> {
        Batch {
            first,
            indexes: &mut self.indexes[..m],
            positions: &mut self.positions[..n],
            normals: &mut self.normals[..n],
            tangents: &mut self.tangents[..n],
            st: &mut self.st[..n],
            lightmap: &mut self.lightmap[..n],
            colors: &mut self.colors[..n],
            light_directions: &mut self.light_directions[..n],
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

fn read_tail(w: &mut impl FnMut() -> u32, n: usize, m: usize) -> Tail {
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

fn vertex(w: &mut impl FnMut() -> u32) -> SurfaceVertex {
    let f = |w: &mut dyn FnMut() -> u32| f32::from_bits(w());
    SurfaceVertex {
        position: std::array::from_fn(|_| f(w)),
        st: std::array::from_fn(|_| f(w)),
        lightmap: std::array::from_fn(|_| f(w)),
        normal: std::array::from_fn(|_| w() as u16 as i16),
        tangent: std::array::from_fn(|_| w() as u16 as i16),
        light_direction: std::array::from_fn(|_| w() as u16 as i16),
        color: std::array::from_fn(|_| w() as u16),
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
    let (mut thinned, mut full, mut wrapped, mut refused) = (0u32, 0u32, 0u32, 0u32);
    let (mut wrong, mut done) = (0u32, false);
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut head = line.split_whitespace();
        match head.next() {
            Some("done") => {
                done = true;
                continue;
            }
            Some("g") => {}
            _ => continue,
        }
        let mut int = || head.next().unwrap().parse::<i64>().unwrap();
        let first = int() as u32;
        let (w, h) = (int() as usize, int() as usize);
        let attribs = int() as u32;
        // A patch of one line keeps it twice: room for at least two each way.
        let (n, m) = (w.max(2) * h.max(2), 6 * (w.max(2) - 1) * (h.max(2) - 1));
        let mut words = head
            .filter(|t| *t != ":" && *t != "=")
            .map(|t| u32::from_str_radix(t, 16).unwrap());
        let mut x = || words.next().unwrap();
        let mut f = || f32::from_bits(x());
        let tolerance = f();
        let mut view = CurveView {
            axis: std::array::from_fn(|_| std::array::from_fn(|_| f())),
            ..CurveView::default()
        };
        view.origin = std::array::from_fn(|_| f());
        view.eye = std::array::from_fn(|_| f());
        view.forward = std::array::from_fn(|_| f());
        view.tolerance = tolerance;
        let center: [f32; 3] = std::array::from_fn(|_| f());
        let radius = f();
        let want_allowed = f();
        let werr: Vec<f32> = (0..w).map(|_| f()).collect();
        let herr: Vec<f32> = (0..h).map(|_| f()).collect();
        let verts: Vec<SurfaceVertex> = (0..w * h).map(|_| vertex(&mut x)).collect();
        let mut tail = read_tail(&mut x, n, m);
        // The counts are decimal; they were read as hex words and are put back.
        let dec = |v: u32| format!("{v:x}").parse::<usize>().unwrap();
        let (want_n, want_m) = (dec(x()), dec(x()));
        let want = read_tail(&mut x, n, m);

        let mut allowed = view.allowed_error(center, radius);
        if fault == 1 {
            allowed = view.tolerance / (view.allowed_error(center, 0.0).recip() * view.tolerance);
        }
        if fault == 2 && allowed.is_finite() {
            allowed *= 1.0001;
        }
        let mut columns: Vec<usize> = lines_kept(&werr, allowed).collect();
        let mut rows: Vec<usize> = lines_kept(&herr, allowed).collect();
        if fault == 3 {
            columns.pop();
        }
        if fault == 4 {
            rows.retain(|&r| r == 0 || r == h - 1);
        }
        let (mut got_n, mut got_m) = (0, 0);
        if !stub {
            let needs = VertexNeeds::from_bits(if fault == 5 { attribs | 1 } else { attribs });
            got_n = rows.len() * columns.len();
            got_m = tail
                .batch(first, n, m)
                .grid(needs, &verts, w, &columns, &rows);
            match fault {
                6 => tail.indexes[..got_m]
                    .chunks_mut(3)
                    .for_each(|t| t.swap(1, 2)),
                7 => tail.positions[..got_n].iter_mut().for_each(|p| p[3] = 0.0),
                _ => {}
            }
        }
        if view.tolerance < 0.0 {
            refused += 1;
        }
        if columns.len() < w.max(2) || rows.len() < h.max(2) {
            thinned += 1;
        } else {
            full += 1;
        }
        if first as usize + got_n > 65536 {
            wrapped += 1;
        }
        let same_allowed = allowed.to_bits() == want_allowed.to_bits()
            || (allowed.is_nan() && want_allowed.is_nan());
        if !same_allowed || (got_n, got_m) != (want_n, want_m) || bits(&tail) != bits(&want) {
            if wrong < 3 {
                eprintln!(
                    "first {first} {w}x{h}: allowed {allowed} vs {want_allowed}, counts {got_n},{got_m} vs {want_n},{want_m}"
                );
            }
            wrong += 1;
        }
    }
    println!(
        "{thinned} patches thinned, {full} drawn whole, {refused} with tolerance below zero, {wrapped} across the index wrap, {wrong} differences"
    );
    if !done || thinned == 0 || full == 0 || wrapped == 0 || refused == 0 || wrong != 0 {
        std::process::exit(1);
    }
}
