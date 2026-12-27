//! Rust arm for the view-pvs check (E5 re-root): calls
//! rust/collision `Space::sees` natively, never the binder, with
//! the map checksum from rust/vfs `block_checksum` seeding the
//! points as CM_LoadMap's checksum did. Case generation mirrors
//! driver.c exactly (same xorshift, same lattice points, same
//! lines) so both arms print identical lines: every eye's 384
//! answers packed as bits, byte k holding answers 8k to 8k+7.
//! Faults 1-5 mirror faults.c; fault 6 is the does-nothing library
//! from stub.c (a map loads with checksum and bounds zero, nothing
//! is seen, no error without a map).
//!
//! usage: drive FAULT SECTION MAP...

use std::io::{BufWriter, Write};
use std::path::Path;

use collision::{Scratch, Space, Vec3};

const POINTS: usize = 384;

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + ((self.next() & 0xffff) as f32 / 65535.0) * (hi - lo)
    }
}

fn make_points(rng: &mut Rng, mins: [f32; 3], maxs: [f32; 3]) -> [[f32; 3]; POINTS] {
    let mut pts = [[0.0f32; 3]; POINTS];
    for (i, pt) in pts.iter_mut().enumerate() {
        for k in 0..3 {
            let mut v = rng.range(mins[k] - 32.0, maxs[k] + 32.0);
            match i % 4 {
                0 => v = 64.0 * (v / 64.0).floor(), // on axial splits
                1 => v = 8.0 * (v / 8.0).floor(),
                2 => v = v.floor() + 0.5,
                _ => {} // anywhere
            }
            pt[k] = v;
        }
    }
    // outside the map on every side
    pts[0] = [mins[0] - 4096.0, mins[1] - 4096.0, mins[2] - 4096.0];
    pts[1] = [maxs[0] + 4096.0, maxs[1] + 4096.0, maxs[2] + 4096.0];
    // exactly on the world bounds
    pts[2] = mins;
    pts[3] = maxs;
    pts
}

/// What CM_PointLeafnum would answer: ties go to the front, axial
/// fast path (faults.c CollisionCluster).
fn collision_cluster(space: &Space, p: [f32; 3]) -> i32 {
    let (leaf, _effort) = space.point_leaf(Vec3(p));
    space.cluster_of_leaf(leaf as i32).unwrap_or(-1)
}

fn sees(space: &Space, fault: i32, eye: [f32; 3], target: [f32; 3]) -> i32 {
    if fault == 6 {
        return 0;
    }
    let r = space.sees(Vec3(eye), Vec3(target)).expect("map loaded");
    match fault {
        1 => 1, // everything is seen
        2 => i32::from(space.sees(Vec3(target), Vec3(eye)).expect("map loaded")),
        3 => {
            // the collision rule for points on a split
            let from = collision_cluster(space, eye);
            let to = collision_cluster(space, target);
            let row = space.pvs_row(from).expect("map loaded");
            i32::from(to >= 0 && row[to as usize >> 3] & (1 << (to & 7)) != 0)
        }
        // a target outside the map counts as seen
        4 => i32::from(collision_cluster(space, target) < 0 || r),
        _ => i32::from(r),
    }
}

fn ask_unloaded(out: &mut impl Write, space: &Space, fault: i32, tag: &str) {
    // Fault 5 (no error without a map) and the stub answer 0; the
    // shim around the real library turned its -1 into this error.
    if fault == 5 || fault == 6 {
        writeln!(out, "errors {tag} answer=0").unwrap();
        return;
    }
    match space.sees(Vec3([0.0; 3]), Vec3([0.0; 3])) {
        None => writeln!(out, "errors {tag} R_PointInLeaf: bad model").unwrap(),
        Some(r) => writeln!(out, "errors {tag} answer={}", i32::from(r)).unwrap(),
    }
}

fn exercise_map(
    out: &mut impl Write,
    space: &mut Space,
    scratch: &mut Scratch,
    fault: i32,
    path: &str,
    label: &str,
) {
    let (checksum, mins, maxs, clusters) = if fault == 6 {
        (0u32, [0.0f32; 3], [0.0f32; 3], 0usize)
    } else {
        let bytes = std::fs::read(path).unwrap_or_default();
        let checksum = vfs::block_checksum(bytes.iter().copied());
        if let Err(e) = space.load(&bytes, scratch) {
            writeln!(out, "world {label} load_error {e:?}").unwrap();
            return;
        }
        let bounds = space.bounds_of(0).expect("world bounds");
        (
            checksum,
            bounds.mins.0,
            bounds.maxs.0,
            space.cluster_count(),
        )
    };
    writeln!(out, "world {label} meta clusters={clusters}").unwrap();
    let mut rng = Rng(0x51ca7 ^ checksum);
    let pts = make_points(&mut rng, mins, maxs);
    let (mut seen, mut self_seen) = (0i32, 0i32);
    for (i, eye) in pts.iter().enumerate() {
        let mut bits = [0u8; POINTS / 8];
        let mut row = 0i32;
        for (j, target) in pts.iter().enumerate() {
            let s = sees(space, fault, *eye, *target);
            if s != 0 {
                bits[j >> 3] |= 1 << (j & 7);
            }
            row += s;
        }
        seen += row;
        self_seen += sees(space, fault, *eye, *eye);
        write!(
            out,
            "world {label} eye{i} ({:.2} {:.2} {:.2}) sees={row} bits=",
            eye[0], eye[1], eye[2]
        )
        .unwrap();
        for byte in bits {
            write!(out, "{byte:02x}").unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(
        out,
        "world {label} total pairs={} seen={seen} self={self_seen}",
        POINTS * POINTS
    )
    .unwrap();
    space.clear();
    ask_unloaded(out, space, fault, "after_clear");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: drive FAULT SECTION MAP...");
        std::process::exit(2);
    }
    let fault: i32 = args[1].parse().unwrap_or(0);
    let section = args[2].as_str();
    let mut space = Space::new();
    let mut scratch = Scratch::default();
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    if section == "all" || section == "errors" {
        ask_unloaded(&mut out, &space, fault, "before_load");
    }
    if section == "all" || section == "world" {
        for path in &args[3..] {
            let label = Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            exercise_map(&mut out, &mut space, &mut scratch, fault, path, &label);
        }
    }
}
