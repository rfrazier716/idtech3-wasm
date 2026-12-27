//! Rust arm for the patch-grid check (E5 re-root): calls
//! rust/render `PatchGrid::subdivide` and `mesh_normals`
//! natively. The C arm writes each case's control points bit
//! for bit to a stream (its generation uses cos/sin, so it is
//! not mirrored) plus the stitching line it inserts; this arm
//! reads the stream, cuts the grid, and does the same work
//! the product text around the crate does (indexes, tangents
//! from the driver's stand-in, bounds, the inserted line),
//! printing a hash of every field the C arm prints a hash of.
//! Faults 1-10 mirror faults.c; fault 11 is the library from
//! stub.c, which cuts nothing and writes no normals.
//!
//! usage: drive STREAM FAULT

use render::{GridVertex, PatchGrid, mesh_normals};

#[derive(Clone)]
struct Grid {
    width: usize,
    height: usize,
    verts: Vec<GridVertex>,
    width_error: Vec<f32>,
    height_error: Vec<f32>,
    indexes: Vec<u16>,
    cull_bounds: [[f32; 3]; 2],
    cull_origin: [f32; 3],
    cull_radius: f32,
    lod_origin: [f32; 3],
    lod_radius: f32,
}

fn hash_float(h: u64, value: f32) -> u64 {
    // All NaNs are one value, as the C comparison had it.
    let bits = if value.is_nan() {
        0x7fc00000
    } else {
        value.to_bits()
    };
    hash_word(h, bits)
}

fn hash_word(h: u64, word: u32) -> u64 {
    let mut h = h;
    for byte in word.to_le_bytes() {
        h = (h ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    h
}

fn hash_grid(grid: &Grid, lightdir: bool) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    h = hash_word(h, grid.width as u32);
    h = hash_word(h, grid.height as u32);
    h = hash_word(h, grid.indexes.len() as u32);
    for vert in &grid.verts {
        for value in vert.xyz.iter().chain(&vert.st).chain(&vert.lightmap) {
            h = hash_float(h, *value);
        }
        for value in vert.normal.iter().chain(&vert.tangent) {
            h = hash_word(h, u32::from(*value as u16));
        }
        for value in &vert.color {
            h = hash_word(h, u32::from(*value));
        }
        if lightdir {
            for value in &vert.lightdir {
                h = hash_word(h, u32::from(*value as u16));
            }
        }
    }
    for value in grid.width_error.iter().chain(&grid.height_error) {
        h = hash_float(h, *value);
    }
    for index in &grid.indexes {
        h = hash_word(h, u32::from(*index));
    }
    for value in grid
        .cull_bounds
        .iter()
        .flatten()
        .chain(&grid.cull_origin)
        .chain([&grid.cull_radius])
        .chain(&grid.lod_origin)
        .chain([&grid.lod_radius])
    {
        h = hash_float(h, *value);
    }
    h
}

/// MakeMeshIndexes, as tr_curve.c writes it.
fn indexes(width: usize, height: usize) -> Vec<u16> {
    let mut out = Vec::new();
    for i in 0..height - 1 {
        for j in 0..width - 1 {
            let v1 = i * width + j + 1;
            let v2 = v1 - 1;
            let v3 = v2 + width;
            let v4 = v3 + 1;
            out.extend([
                v2 as u16, v3 as u16, v1 as u16, v1 as u16, v3 as u16, v4 as u16,
            ]);
        }
    }
    out
}

/// MakeMeshTangentVectors with driver.c's R_CalcTangentVectors
/// stand-in, in the same triangle order.
fn tangents(verts: &mut [GridVertex], indexes: &[u16]) {
    let mut work = verts.to_vec();
    for tri in indexes.chunks_exact(3) {
        let dv = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let (xyz0, st1, normal0, lightmap0) = (
            work[dv[0]].xyz[0],
            work[dv[1]].st[1],
            work[dv[2]].normal[0],
            work[dv[2]].lightmap[0],
        );
        let normals1 = [
            work[dv[1]].normal[1],
            work[dv[2]].normal[1],
            work[dv[0]].normal[1],
        ];
        for i in 0..3 {
            work[dv[i]].tangent[0] = (xyz0 * 3.0 + st1 * 100.0 + f32::from(normal0)) as i32 as i16;
            work[dv[i]].tangent[1] = normals1[i];
            work[dv[i]].tangent[2] = (lightmap0 * 1000.0) as i32 as i16;
            work[dv[i]].tangent[3] = i as i16;
        }
    }
    for (vert, done) in verts.iter_mut().zip(&work) {
        vert.tangent = done.tangent;
    }
}

/// R_CreateSurfaceGridMesh's bounds, as tr_curve.c writes them.
fn finish(
    width: usize,
    height: usize,
    mut verts: Vec<GridVertex>,
    width_error: Vec<f32>,
    height_error: Vec<f32>,
    lod: Option<([f32; 3], f32)>,
) -> Grid {
    let indexes = indexes(width, height);
    tangents(&mut verts, &indexes);
    let mut mins = [99999.0f32; 3];
    let mut maxs = [-99999.0f32; 3];
    for vert in &verts {
        for i in 0..3 {
            if vert.xyz[i] < mins[i] {
                mins[i] = vert.xyz[i];
            }
            if vert.xyz[i] > maxs[i] {
                maxs[i] = vert.xyz[i];
            }
        }
    }
    let origin = [
        (mins[0] + maxs[0]) * 0.5,
        (mins[1] + maxs[1]) * 0.5,
        (mins[2] + maxs[2]) * 0.5,
    ];
    let tmp = [
        mins[0] - origin[0],
        mins[1] - origin[1],
        mins[2] - origin[2],
    ];
    let radius = ((tmp[0] * tmp[0] + tmp[1] * tmp[1] + tmp[2] * tmp[2]) as f64).sqrt() as f32;
    let (lod_origin, lod_radius) = lod.unwrap_or((origin, radius));
    Grid {
        width,
        height,
        verts,
        width_error,
        height_error,
        indexes,
        cull_bounds: [mins, maxs],
        cull_origin: origin,
        cull_radius: radius,
        lod_origin,
        lod_radius,
    }
}

fn subdivide(
    fault: i32,
    points: &[GridVertex],
    width: usize,
    height: usize,
    tolerance: f32,
) -> Grid {
    if fault == 11 {
        // stub.c: the control points as they are, no errors.
        return finish(
            width,
            height,
            points.to_vec(),
            vec![0.0; width],
            vec![0.0; height],
            None,
        );
    }
    // Faults 1 and 2 spoil the tolerance.
    let tolerance = match fault {
        1 => tolerance * 2.0,
        2 => tolerance * 1.01,
        _ => tolerance,
    };
    let cut = PatchGrid::subdivide(points, width, tolerance);
    let (out_width, out_height) = (cut.width(), cut.height());
    let mut rows = cut.rows;
    let mut errors = cut.errors;
    // Faults 3-9 spoil one thing in the cut grid.
    match fault {
        3 if out_width > 1 && out_height > 1 => rows[1][1].xyz[2] += 0.001,
        4 => rows[0][0].color[1] ^= 1,
        5 if out_width > 1 => errors[0][1] *= 1.0001,
        6 if out_height > 1 => errors[1][out_height - 2] *= 1.0001,
        7 => rows[0][0].normal[0] = rows[0][0].normal[0].wrapping_add(1),
        8 => {
            let last = &mut rows[out_height - 1][out_width - 1];
            last.st[0] = -last.st[0];
        }
        9 if out_width > 1 => rows[0][1].lightdir[0] = 7,
        _ => {}
    }
    finish(
        out_width,
        out_height,
        rows.into_iter().flatten().collect(),
        errors[0][..out_width].to_vec(),
        errors[1][..out_height].to_vec(),
        None,
    )
}

/// LerpDrawVert: only position, picture, light map and colour
/// are blended; the rest is made again (or, for the light
/// direction, left out of the comparison as in driver.c).
fn between(a: &GridVertex, b: &GridVertex) -> GridVertex {
    let half = |x: f32, y: f32| 0.5 * (x + y);
    GridVertex {
        xyz: std::array::from_fn(|i| half(a.xyz[i], b.xyz[i])),
        st: std::array::from_fn(|i| half(a.st[i], b.st[i])),
        lightmap: std::array::from_fn(|i| half(a.lightmap[i], b.lightmap[i])),
        color: std::array::from_fn(|i| {
            ((u32::from(a.color[i]) + u32::from(b.color[i])) >> 1) as u16
        }),
        ..GridVertex::default()
    }
}

/// R_GridInsertColumn / R_GridInsertRow on this arm's grid.
/// The C arm inserts into its own grid; when the cut differs
/// (a fault), the line's place is clamped into this grid, and
/// the cut's hash line has already caught the fault.
fn insert(
    fault: i32,
    grid: &Grid,
    kind: i32,
    column: usize,
    row: usize,
    point: [f32; 3],
    err: f32,
) -> Grid {
    if grid.width < 2 || grid.height < 2 {
        return grid.clone();
    }
    let lod = Some((grid.lod_origin, grid.lod_radius));
    let mut rows: Vec<Vec<GridVertex>>;
    let (width_error, height_error);
    if kind == 1 {
        let column = column.clamp(1, grid.width - 1);
        let row = row.min(grid.height - 1);
        rows = (0..grid.height)
            .map(|j| {
                let mut line: Vec<GridVertex> =
                    grid.verts[j * grid.width..(j + 1) * grid.width].to_vec();
                let mut vert = between(&line[column - 1], &line[column]);
                if j == row {
                    vert.xyz = point;
                }
                line.insert(column, vert);
                line
            })
            .collect();
        width_error = {
            let mut e = grid.width_error.clone();
            e.insert(column, err);
            e
        };
        height_error = grid.height_error.clone();
    } else {
        let row = row.clamp(1, grid.height - 1);
        let column = column.min(grid.width - 1);
        rows = (0..grid.height)
            .map(|j| grid.verts[j * grid.width..(j + 1) * grid.width].to_vec())
            .collect();
        let mut line: Vec<GridVertex> = (0..grid.width)
            .map(|j| between(&rows[row - 1][j], &rows[row][j]))
            .collect();
        line[column].xyz = point;
        rows.insert(row, line);
        width_error = grid.width_error.clone();
        height_error = {
            let mut e = grid.height_error.clone();
            e.insert(row, err);
            e
        };
    }
    let (width, height) = (rows[0].len(), rows.len());
    if fault != 11 {
        mesh_normals(&mut rows);
        if fault == 10 {
            // A normal rounded otherwise, at the middle.
            let middle = &mut rows[height / 2][width / 2];
            middle.normal[2] = middle.normal[2].wrapping_neg();
        }
    }
    finish(
        width,
        height,
        rows.into_iter().flatten().collect(),
        width_error,
        height_error,
        lod,
    )
}

fn unhex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).expect("hex")
}

fn vertex(text: &str) -> GridVertex {
    let float = |i: usize| f32::from_bits(unhex(&text[i * 8..i * 8 + 8]));
    let short = |i: usize| unhex(&text[56 + i * 4..56 + i * 4 + 4]) as u16;
    GridVertex {
        xyz: [float(0), float(1), float(2)],
        st: [float(3), float(4)],
        lightmap: [float(5), float(6)],
        normal: std::array::from_fn(|i| short(i) as i16),
        tangent: std::array::from_fn(|i| short(4 + i) as i16),
        lightdir: std::array::from_fn(|i| short(8 + i) as i16),
        color: std::array::from_fn(|i| short(12 + i)),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let stream = std::fs::read_to_string(&args[1]).expect("stream");
    let fault: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let mut lines = stream.lines();
    let (mut cases, mut seen) = (0, [0; 6]);
    while let Some(head) = lines.next() {
        let words: Vec<&str> = head.split(' ').collect();
        assert_eq!(words[0], "in");
        let case: i32 = words[1].parse().expect("case");
        let width: usize = words[2].parse().expect("width");
        let height: usize = words[3].parse().expect("height");
        let tolerance = f32::from_bits(unhex(words[4]));
        let points: Vec<GridVertex> = words[5..].iter().map(|w| vertex(w)).collect();
        assert_eq!(points.len(), width * height);
        let grid = subdivide(fault, &points, width, height, tolerance);
        seen[0] += usize::from(grid.width == 65 || grid.height == 65);
        seen[1] += usize::from(grid.width < width || grid.height < height);
        seen[2] += usize::from(grid.width > width || grid.height > height);
        seen[3] += usize::from(grid.height != height && grid.width == height);
        let ins: Vec<&str> = lines.next().expect("insert line").split(' ').collect();
        assert_eq!(ins[0], "ins");
        let kind: i32 = ins[1].parse().expect("kind");
        let mut inserted = String::from("-");
        if kind != 0 {
            let column: usize = ins[2].parse().expect("column");
            let row: usize = ins[3].parse().expect("row");
            let point = [
                f32::from_bits(unhex(ins[4])),
                f32::from_bits(unhex(ins[5])),
                f32::from_bits(unhex(ins[6])),
            ];
            let err = f32::from_bits(unhex(ins[7]));
            seen[3 + kind as usize] += 1;
            inserted = format!(
                "{:016x}",
                hash_grid(&insert(fault, &grid, kind, column, row, point, err), false)
            );
        }
        println!("{case} {:016x} {inserted}", hash_grid(&grid, true));
        cases += 1;
    }
    println!("{cases} cases");
    println!(
        "seen: grid size limit, lines dropped, lines added, laid on side, columns inserted, rows inserted: {} {} {} {} {} {}",
        seen[0], seen[1], seen[2], seen[3], seen[4], seen[5]
    );
    println!("done");
}
