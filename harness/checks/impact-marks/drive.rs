//! Impact marks, Rust arm: render::MarkedWorld called
//! natively, with driver.c case generation (Vary included)
//! and the tr_marks_rust.c glue around the crate made as the
//! C glue made it. Faults 1-19 are faults.c, each in the
//! entry point it sat in; fault 20 is stub.c, a library that
//! does nothing.
//!
//! argv: fault map queries
#![allow(dead_code)]
use std::io::Write;

const STUB: i32 = 20;
const MAX_POINTS: i32 = 384;
const MAX_PIECES: i32 = 128;

struct Drive {
    fault: i32,
    rng: Rng,
    out: std::io::BufWriter<std::io::Stdout>,
}
impl Drive {
    fn print(&mut self, text: &str) {
        self.out.write_all(text.as_bytes()).unwrap();
    }
    // Vary of driver.c, on the file bytes before loading.
    fn vary(&mut self, file: &mut [u8], version: i32) {
        let lump = |file: &[u8], index: usize| -> (usize, usize) {
            let at = 8 + index * 8;
            let offset = i32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            let length = i32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()) as usize;
            (offset, length)
        };
        let get_i32 = |file: &[u8], at: usize| i32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        let get_f32 = |file: &[u8], at: usize| f32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        let (shaders, shaders_len) = lump(file, 1);
        let (planes, planes_len) = lump(file, 2);
        let (leaf_surfaces, leaf_len) = lump(file, 5);
        let (vertices, _) = lump(file, 10);
        let (surfaces, surfaces_len) = lump(file, 13);
        let num_shaders = shaders_len / 72;
        let num_surfaces = surfaces_len / 104;
        let num_planes = planes_len / 16;
        let num_leaf_surfaces = leaf_len / 4;
        for i in 0..num_shaders {
            let flags: [i32; 3] = [0x20, 0x10, 0x10 | 0x4];
            let surface_flags = if self.rng.random(8) != 0 {
                0
            } else {
                flags[self.rng.random(3) as usize]
            };
            let content_flags: i32 = if self.rng.random(12) != 0 { 1 } else { 64 };
            file[shaders + i * 72 + 64..shaders + i * 72 + 68]
                .copy_from_slice(&surface_flags.to_le_bytes());
            file[shaders + i * 72 + 68..shaders + i * 72 + 72]
                .copy_from_slice(&content_flags.to_le_bytes());
        }
        for i in 0..num_surfaces {
            let at = surfaces + i * 104;
            if get_i32(file, at + 8) != 1 { continue; }
            if self.rng.random(if version == 1 { 3 } else { 10 }) == 0 {
                file[at + 8..at + 12].copy_from_slice(&3i32.to_le_bytes());
            }
            if self.rng.random(6) == 0 {
                for j in 0..3 {
                    let value = get_f32(file, at + 84 + j * 4) + self.rng.between(-0.5, 0.5);
                    file[at + 84 + j * 4..at + 88 + j * 4].copy_from_slice(&value.to_le_bytes());
                }
            }
            if version == 2 && self.rng.random(4) == 0 {
                let first_vert = get_i32(file, at + 12) as usize;
                let num_verts = get_i32(file, at + 16);
                let first: V3 = [0, 1, 2].map(|j| get_f32(file, vertices + first_vert * 44 + j * 4));
                for j in 1..num_verts {
                    let at = vertices + (first_vert + j as usize) * 44;
                    let xyz: V3 = [0, 1, 2].map(|k| get_f32(file, at + k * 4));
                    let away = sub(xyz, first);
                    let moved = ma(first, 100.0, away);
                    for k in 0..3 {
                        file[at + k * 4..at + k * 4 + 4].copy_from_slice(&moved[k].to_le_bytes());
                    }
                }
            }
        }
        for i in 0..num_planes {
            if self.rng.random(8) == 0 {
                for j in 0..3 {
                    let at = planes + i * 16 + j * 4;
                    let value = get_f32(file, at) + self.rng.between(-0.2, 0.2);
                    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        if version == 2 {
            for i in 0..num_leaf_surfaces {
                if self.rng.random(4) == 0 {
                    let value = self.rng.random(num_surfaces as u32) as i32;
                    file[leaf_surfaces + i * 4..leaf_surfaces + i * 4 + 4]
                        .copy_from_slice(&value.to_le_bytes());
                }
            }
        }
    }
    // R_LoadMarkSurfaces of the shim, with faults 1-9 in the
    // add entry point. None when the map cannot be used.
    fn load_marks(&self, bytes: &[u8], map: &MapData) -> Option<render::MarkedWorld> {
        if self.fault == STUB {
            // The stub's dummy world; add and project do nothing.
            let bsp = formats::bsp::Bsp::open(bytes).ok()?;
            return render::MarkedWorld::new(&bsp).ok();
        }
        let bsp = formats::bsp::Bsp::open(bytes).ok()?;
        let mut world = render::MarkedWorld::new(&bsp).ok()?;
        for (i, surface) in map.surfaces.iter().enumerate() {
            // The shader the driver finds by name: the last map
            // shader of that name decides its flags.
            let name = &map.shaders[surface.shader_num as usize].name;
            let (mut surface_flags, mut content_flags) = (0, 0);
            for shader in if surface.default_shader { &[][..] } else { &map.shaders[..] } {
                if &shader.name == name {
                    surface_flags = shader.surface_flags;
                    content_flags = shader.contents;
                }
            }
            if surface_flags & (0x10 | 0x20) != 0 || content_flags & 64 != 0 {
                continue;
            }
            #[derive(Clone, Copy, PartialEq)]
            enum Shape { Flat, Curved, Mesh }
            let mut shape = match surface.kind {
                Kind::Face => Shape::Flat,
                Kind::Grid => Shape::Curved,
                Kind::Triangles => Shape::Mesh,
                _ => continue,
            };
            let (mut normal, mut dist) = surface.cull_plane.unwrap_or(([0.0; 3], 0.0));
            let mut number = i;
            let mut indexes: &[u16] = surface.indexes();
            match self.fault {
                1 if number % 16 == 3 => continue,
                2 if shape == Shape::Flat => shape = Shape::Mesh,
                3 if shape == Shape::Curved => shape = Shape::Mesh,
                4 if shape == Shape::Mesh => shape = Shape::Curved,
                5 => dist += 64.0,
                6 => normal = scale(normal, -1.0),
                7 => number += 1,
                8 => indexes = &indexes[..indexes.len().saturating_sub(3)],
                9 => {
                    indexes = if indexes.len() >= 3 { &indexes[3..] } else { &[] };
                }
                _ => {}
            }
            if indexes.is_empty() { continue; }
            let shape = match shape {
                Shape::Flat => render::Shape::Flat(render::Plane { normal, dist }),
                Shape::Curved => render::Shape::Curved,
                Shape::Mesh => render::Shape::Mesh,
            };
            let verts = surface.verts();
            let triangles = indexes.chunks_exact(3)
                .map(|tri| [tri[0], tri[1], tri[2]].map(|corner| verts[corner as usize].xyz));
            world.add(number, shape, triangles);
        }
        Some(world)
    }
    fn aim(&mut self, map: &MapData) -> (V3, V3) {
        let surface = loop {
            let surface = &map.surfaces[self.rng.random(map.surfaces.len() as u32) as usize];
            if matches!(surface.kind, Kind::Face | Kind::Grid | Kind::Triangles)
                && !surface.indexes().is_empty() {
                break surface;
            }
        };
        let indexes = surface.indexes();
        let at = 3 * self.rng.random((indexes.len() / 3) as u32) as usize;
        let corner = [indexes[at], indexes[at + 1], indexes[at + 2]];
        let verts = surface.verts();
        let a = sub(verts[corner[1] as usize].xyz, verts[corner[0] as usize].xyz);
        let b = sub(verts[corner[2] as usize].xyz, verts[corner[0] as usize].xyz);
        let u = self.rng.between(0.0, 1.0);
        let v = self.rng.between(0.0, 1.0 - u);
        let mut at = ma(verts[corner[0] as usize].xyz, u, a);
        at = ma(at, v, b);
        let mut normal = cross(b, a);
        if surface.kind == Kind::Face {
            normal = surface.cull_plane.unwrap().0;
        }
        normalize(&mut normal);
        (at, normal)
    }
    fn project(&mut self, map: &MapData, world: &mut Option<render::MarkedWorld>,
               version: i32, number: i32) {
        let corners = [4, 4, 4, 4, 4, 4, 4, 3, 5, 8, 1, 2, 30, 58, 59, 60, 61, 62, 64, 70];
        let paths = [-20.0f32, -20.0, -20.0, -20.0, -64.0, -1.0, -200.0, 0.0, 20.0];
        let count = corners[self.rng.random(corners.len() as u32) as usize];
        let radius = if count > 50 && self.rng.random(2) != 0 {
            self.rng.between(500.0, 4000.0)
        } else if self.rng.random(12) != 0 {
            self.rng.between(1.0, 64.0)
        } else {
            self.rng.between(64.0, 600.0)
        };
        let turn = self.rng.between(0.0, 7.0);
        let max_points = if self.rng.random(8) != 0 {
            MAX_POINTS
        } else {
            self.rng.random(24) as i32 - 1
        };
        let max_pieces = if self.rng.random(8) != 0 {
            MAX_PIECES
        } else {
            1 + self.rng.random(6) as i32
        };
        let (at, mut normal) = self.aim(map);
        if self.rng.random(3) == 0 {
            for i in 0..3 {
                normal[i] += self.rng.between(-1.2, 1.2);
            }
            normalize(&mut normal);
        }
        let right = perpendicular(normal);
        let mut up = cross(right, normal);
        if self.rng.random(16) == 0 {
            up = scale(up, -1.0);
        }
        let mut polygon: Vec<V3> = Vec::new();
        for i in 0..count {
            let angle = turn + (i * 2) as f32 * std::f32::consts::PI / count as f32;
            let cos = cosf(angle);
            let sin = sinf(angle);
            let point = ma(at, radius * cos, right);
            polygon.push(ma(point, radius * sin, up));
        }
        // VectorScale(normal, paths[Random(9)], path) reads the
        // path length once per component, in component order.
        let mut path = [0.0; 3];
        for i in 0..3 {
            path[i] = normal[i] * paths[self.rng.random(paths.len() as u32) as usize];
        }
        if self.rng.random(100) == 0 {
            let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, 150000.0, -150000.0];
            if self.rng.random(2) != 0 {
                let value = odd[self.rng.random(6) as usize];
                let corner = self.rng.random(count as u32) as usize;
                let component = self.rng.random(3) as usize;
                polygon[corner][component] = value;
            } else {
                let value = odd[self.rng.random(6) as usize];
                let component = self.rng.random(3) as usize;
                path[component] = value;
            }
        }
        let meshes = self.rng.random(2) != 0;
        let sentinel = f32::from_bits(0x55555555);
        let mut points = vec![[sentinel; 3]; (MAX_POINTS + 80) as usize];
        let mut pieces = vec![[0x55555555i32; 2]; MAX_PIECES as usize];
        if number % 16 == 0 {
            points[..count as usize].copy_from_slice(&polygon);
        }
        // R_MarkFragments of the shim, faults 10-19 in the
        // project entry point.
        let mut result = 0i32;
        if let Some(world) = world.as_mut() {
            if self.fault != STUB {
                let mut query_meshes = meshes;
                let mut query_points = max_points.max(0);
                let mut query_pieces = max_pieces.max(0);
                let mut query_polygon: &[V3] = &polygon;
                let mut query_path = path;
                match self.fault {
                    10 => query_meshes = !query_meshes,
                    11 => query_points += 1,
                    12 if query_pieces > 1 => query_pieces -= 1,
                    13 if count > 1 => query_polygon = &polygon[..count as usize - 1],
                    14 => query_path = scale(query_path, 1.5),
                    15 => query_path[0] += 0.001,
                    _ => {}
                }
                if let Some(projection) = render::Projection::new(query_polygon, query_path) {
                    let room = render::Room {
                        points: query_points as usize,
                        pieces: query_pieces as usize,
                    };
                    let found = world.project(&projection, query_meshes, room);
                    let found_points: Vec<V3> = found.points().to_vec();
                    let ranges: Vec<(i32, i32)> = found.ranges()
                        .map(|range| (range.start as i32, range.len() as i32)).collect();
                    points[..found_points.len()].copy_from_slice(&found_points);
                    pieces[..ranges.len()].copy_from_slice(
                        &ranges.iter().map(|&(a, b)| [a, b]).collect::<Vec<_>>());
                    result = ranges.len() as i32;
                }
                if self.fault == 16 && result > 0 {
                    points[0][2] += 0.01;
                }
                if self.fault == 17 && result > 0 {
                    pieces[result as usize - 1][1] -= 1;
                }
                if self.fault == 18 && result > 1 {
                    pieces.swap(0, 1);
                }
                if self.fault == 19 && result > 0 {
                    result -= 1;
                }
            }
        }
        let mut hash = 14695981039346656037u64;
        for point in &points {
            for value in point {
                let value = if value.is_nan() { 12345.0 } else { *value };
                let mut word = value.to_bits();
                if word == 0x80000000 { word = 0; }
                hash = (hash ^ word as u64).wrapping_mul(1099511628211);
            }
        }
        for piece in &pieces {
            for value in piece {
                hash = (hash ^ *value as u32 as u64).wrapping_mul(1099511628211);
            }
        }
        self.print(&format!("v{} {} corners {} meshes {} pieces {} of {} {:016x}\n",
                            version, number, count, meshes as i32, result, max_pieces, hash));
    }
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args[1].parse().unwrap();
    let queries: i32 = args[3].parse().unwrap();
    let original = std::fs::read(&args[2]).expect("a map file");
    let mut drive = Drive {
        fault, rng: Rng(0),
        out: std::io::BufWriter::new(std::io::stdout()),
    };
    for version in 0..3 {
        drive.rng = Rng(2463534242 + version as u32);
        let mut bytes = original.clone();
        // The lightmaps lump is emptied in ReadFile; nothing
        // here reads it.
        if version != 0 {
            drive.vary(&mut bytes, version);
        }
        let map = load_map(&bytes);
        let mut world = drive.load_marks(&bytes, &map);
        let kinds = |kind: Kind| map.surfaces.iter().filter(|s| s.kind == kind).count();
        drive.print(&format!("v{} world flat {} curved {} mesh {}\n",
                             version, kinds(Kind::Face), kinds(Kind::Grid), kinds(Kind::Triangles)));
        for i in 0..queries {
            drive.project(&map, &mut world, version, i);
        }
    }
    drive.print("done\n");
    drive.out.flush().unwrap();
}

// cosf and sinf as the C arm's libm (musl) computes them:
// the double polynomials __cosdf and __sindf after argument
// reduction. The correctly rounded values differ by one last
// bit now and then, and the polygon points are hashed.
fn sindf(x: f64) -> f32 {
    let s1 = -(0x15555554cbac77u64 as f64) * 2f64.powi(-55);
    let s2 = (0x111110896efbb2u64 as f64) * 2f64.powi(-59);
    let s3 = -(0x1a00f9e2cae774u64 as f64) * 2f64.powi(-65);
    let s4 = (0x16cd878c3b46a7u64 as f64) * 2f64.powi(-71);
    let z = x * x;
    let w = z * z;
    let r = s3 + z * s4;
    let s = z * x;
    ((x + s * (s1 + z * s2)) + s * w * r) as f32
}
fn cosdf(x: f64) -> f32 {
    let c0 = -(0x1ffffffd0c5e81u64 as f64) * 2f64.powi(-54);
    let c1 = (0x155553e1053a42u64 as f64) * 2f64.powi(-57);
    let c2 = -(0x16c087e80f1e27u64 as f64) * 2f64.powi(-62);
    let c3 = (0x199342e0ee5069u64 as f64) * 2f64.powi(-68);
    let z = x * x;
    let w = z * z;
    let r = c2 + z * c3;
    (((1.0 + z * c0) + w * c1) + (w * z) * r) as f32
}
fn rem_pio2f(x: f32) -> (i32, f64) {
    let toint = 1.5 / f64::EPSILON;
    let pio4 = (0x1921fb6u64 as f64) * 2f64.powi(-25);
    let invpio2 = 6.36619772367581382433e-01;
    let pio2_1 = 1.57079631090164184570e+00;
    let pio2_1t = 1.58932547735281966916e-08;
    let mut fn_ = x as f64 * invpio2 + toint - toint;
    let mut n = fn_ as i32;
    let mut y = x as f64 - fn_ * pio2_1 - fn_ * pio2_1t;
    if y < -pio4 {
        n -= 1;
        fn_ -= 1.0;
        y = x as f64 - fn_ * pio2_1 - fn_ * pio2_1t;
    } else if y > pio4 {
        n += 1;
        fn_ += 1.0;
        y = x as f64 - fn_ * pio2_1 - fn_ * pio2_1t;
    }
    (n, y)
}
fn sinf(x: f32) -> f32 {
    let pio2 = std::f64::consts::FRAC_PI_2;
    let ix = x.to_bits() & 0x7fffffff;
    let sign = x.to_bits() >> 31 != 0;
    if ix <= 0x3f490fda {
        if ix < 0x39800000 {
            return x;
        }
        return sindf(x as f64);
    }
    if ix <= 0x407b53d1 {
        if ix <= 0x4016cbe3 {
            return if sign { -cosdf(x as f64 + pio2) } else { cosdf(x as f64 - pio2) };
        }
        return sindf(if sign { -(x as f64 + 2.0 * pio2) } else { -(x as f64 - 2.0 * pio2) });
    }
    if ix <= 0x40e231d5 {
        if ix <= 0x40afeddf {
            return if sign { cosdf(x as f64 + 3.0 * pio2) } else { -cosdf(x as f64 - 3.0 * pio2) };
        }
        return sindf(if sign { x as f64 + 4.0 * pio2 } else { x as f64 - 4.0 * pio2 });
    }
    if ix >= 0x7f800000 {
        return x - x;
    }
    let (n, y) = rem_pio2f(x);
    match n & 3 {
        0 => sindf(y),
        1 => cosdf(y),
        2 => sindf(-y),
        _ => -cosdf(y),
    }
}
fn cosf(x: f32) -> f32 {
    let pio2 = std::f64::consts::FRAC_PI_2;
    let ix = x.to_bits() & 0x7fffffff;
    let sign = x.to_bits() >> 31 != 0;
    if ix <= 0x3f490fda {
        if ix < 0x39800000 {
            return 1.0;
        }
        return cosdf(x as f64);
    }
    if ix <= 0x407b53d1 {
        if ix > 0x4016cbe3 {
            return -cosdf(if sign { x as f64 + 2.0 * pio2 } else { x as f64 - 2.0 * pio2 });
        }
        return if sign { sindf(x as f64 + pio2) } else { sindf(pio2 - x as f64) };
    }
    if ix <= 0x40e231d5 {
        if ix > 0x40afeddf {
            return cosdf(if sign { x as f64 + 4.0 * pio2 } else { x as f64 - 4.0 * pio2 });
        }
        return if sign { sindf(-(x as f64) - 3.0 * pio2) } else { sindf(x as f64 - 3.0 * pio2) };
    }
    if ix >= 0x7f800000 {
        return x - x;
    }
    let (n, y) = rem_pio2f(x);
    match n & 3 {
        0 => cosdf(y),
        1 => sindf(-y),
        2 => -cosdf(y),
        _ => sindf(y),
    }
}
// ---- case generation, mirroring driver.c ----
struct Rng(u32);
impl Rng {
    fn random(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 4) % below
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.random(1 << 20) as f32 / 1048576.0)
    }
}

type V3 = [f32; 3];
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn scale(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
// VectorMA(v, s, b, o): o[i] = v[i] + b[i] * s
fn ma(v: V3, s: f32, b: V3) -> V3 { [v[0] + b[0] * s, v[1] + b[1] * s, v[2] + b[2] * s] }
fn length(v: V3) -> f32 { (dot(v, v) as f64).sqrt() as f32 }
fn normalize(v: &mut V3) -> f32 {
    let mut len = dot(*v, *v);
    if len != 0.0 {
        let ilength = 1.0 / ((len as f64).sqrt() as f32);
        len *= ilength;
        *v = scale(*v, ilength);
    }
    len
}
fn normalize2(v: V3) -> V3 {
    let len = dot(v, v);
    if len != 0.0 {
        let ilength = 1.0 / ((len as f64).sqrt() as f32);
        scale(v, ilength)
    } else {
        [0.0; 3]
    }
}
fn perpendicular(src: V3) -> V3 {
    let mut pos = 0;
    let mut minelem = 1.0f32;
    for i in 0..3 {
        if src[i].abs() < minelem {
            pos = i;
            minelem = src[i].abs();
        }
    }
    let mut temp = [0.0; 3];
    temp[pos] = 1.0;
    // ProjectPointOnPlane
    let mut inv_denom = dot(src, src);
    inv_denom = 1.0 / inv_denom;
    let d = dot(src, temp) * inv_denom;
    let n = scale(src, inv_denom);
    let mut dst = [temp[0] - d * n[0], temp[1] - d * n[1], temp[2] - d * n[2]];
    normalize(&mut dst);
    dst
}
fn direction(rng: &mut Rng) -> V3 {
    loop {
        let mut out = [rng.between(-1.0, 1.0), rng.between(-1.0, 1.0), rng.between(-1.0, 1.0)];
        if normalize(&mut out) != 0.0 {
            return out;
        }
    }
}

// ---- map loading, mirroring tr_bsp.c as the drivers set it up ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Skip, Face, Grid, Triangles, Flare }
#[derive(Clone, Copy)]
struct Vert { xyz: V3, normal: [i16; 3] }
struct Grid {
    width: usize,
    height: usize,
    verts: Vec<Vert>,
    indexes: Vec<u16>,
    width_lod_error: Vec<f32>,
    height_lod_error: Vec<f32>,
    lod_origin: V3,
    lod_radius: f32,
    lod_stitched: bool,
}
struct Surf {
    kind: Kind,
    verts: Vec<Vert>,
    indexes: Vec<u16>,
    cull_plane: Option<(V3, f32)>,
    // cullinfo: type bits 1 box, 2 sphere, 4 plane
    cull_type: i32,
    bounds: [V3; 2],
    center: V3,
    radius: f32,
    fog_index: i32,
    shader_num: i32,
    // ParseFace puts the default shader on a face with too
    // many points.
    default_shader: bool,
    grid: Option<Box<Grid>>,
}
impl Surf {
    fn verts(&self) -> &[Vert] {
        match &self.grid { Some(g) => &g.verts, None => &self.verts }
    }
    fn indexes(&self) -> &[u16] {
        match &self.grid { Some(g) => &g.indexes, None => &self.indexes }
    }
}
fn pack_normal(v: V3) -> [i16; 3] {
    // The drivers' R_VaoPackNormal: truncation.
    [0, 1, 2].map(|i| (v[i] * 32767.0) as i32 as i16)
}
fn unpack_normal(p: [i16; 3]) -> V3 {
    // The drivers' R_VaoUnpackNormal: VectorScale(pack, 1 / 32767.0f).
    [0, 1, 2].map(|i| p[i] as f32 * (1.0 / 32767.0f32))
}
fn clear_bounds() -> [V3; 2] { [[f32::MAX; 3], [f32::MIN; 3]] }
fn add_point(bounds: &mut [V3; 2], p: V3) {
    for i in 0..3 {
        if p[i] < bounds[0][i] { bounds[0][i] = p[i]; }
        if p[i] > bounds[1][i] { bounds[1][i] = p[i]; }
    }
}
fn mesh_indexes(width: usize, height: usize) -> Vec<u16> {
    let mut indexes = Vec::new();
    for i in 0..height - 1 {
        for j in 0..width - 1 {
            let v1 = (i * width + j + 1) as u16;
            let v2 = v1 - 1;
            let v3 = v2 + width as u16;
            let v4 = v3 + 1;
            indexes.extend_from_slice(&[v2, v3, v1, v1, v3, v4]);
        }
    }
    indexes
}
// MakeMeshNormals of tr_curve.c, with the drivers' pack.
fn mesh_normals(width: usize, height: usize, verts: &mut [Vert]) {
    const NEIGHBORS: [(i32, i32); 8] = [(0,1),(1,1),(1,0),(1,-1),(0,-1),(-1,-1),(-1,0),(-1,1)];
    let xyz: Vec<V3> = verts.iter().map(|v| v.xyz).collect();
    let mut wrap_width = true;
    for i in 0..height {
        let delta = sub(xyz[i * width], xyz[i * width + width - 1]);
        if dot(delta, delta) > 1.0 { wrap_width = false; break; }
    }
    let mut wrap_height = true;
    for i in 0..width {
        let delta = sub(xyz[i], xyz[(height - 1) * width + i]);
        if dot(delta, delta) > 1.0 { wrap_height = false; break; }
    }
    for i in 0..width {
        for j in 0..height {
            let base = xyz[j * width + i];
            let mut around = [[0.0; 3]; 8];
            let mut good = [false; 8];
            for k in 0..8 {
                for dist in 1..=3i32 {
                    let mut x = i as i32 + NEIGHBORS[k].0 * dist;
                    let mut y = j as i32 + NEIGHBORS[k].1 * dist;
                    if wrap_width {
                        if x < 0 { x = width as i32 - 1 + x; }
                        else if x >= width as i32 { x = 1 + x - width as i32; }
                    }
                    if wrap_height {
                        if y < 0 { y = height as i32 - 1 + y; }
                        else if y >= height as i32 { y = 1 + y - height as i32; }
                    }
                    if x < 0 || x >= width as i32 || y < 0 || y >= height as i32 { break; }
                    let mut temp = sub(xyz[y as usize * width + x as usize], base);
                    if normalize(&mut temp) < 0.001 { continue; }
                    good[k] = true;
                    around[k] = temp;
                    break;
                }
            }
            let mut sum = [0.0; 3];
            for k in 0..8 {
                if !good[k] || !good[(k + 1) & 7] { continue; }
                let mut normal = cross(around[(k + 1) & 7], around[k]);
                if normalize(&mut normal) < 0.001 { continue; }
                sum = add(normal, sum);
            }
            verts[j * width + i].normal = pack_normal(normalize2(sum));
        }
    }
}
fn grid_from_rows(rows: Vec<Vec<Vert>>, errors: [[f32; render::GRID_MAX]; 2]) -> Grid {
    let height = rows.len();
    let width = rows.first().map_or(0, Vec::len);
    let mut verts: Vec<Vert> = rows.into_iter().flatten().collect();
    mesh_normals(width, height, &mut verts);
    Grid {
        width, height,
        indexes: mesh_indexes(width, height),
        verts,
        width_lod_error: errors[0][..width].to_vec(),
        height_lod_error: errors[1][..height].to_vec(),
        lod_origin: [0.0; 3],
        lod_radius: 0.0,
        lod_stitched: false,
    }
}
fn grid_bounds(g: &Grid) -> ([V3; 2], V3, f32) {
    let mut bounds = clear_bounds();
    for v in &g.verts { add_point(&mut bounds, v.xyz); }
    let center = scale(add(bounds[0], bounds[1]), 0.5);
    let radius = length(sub(bounds[0], center));
    (bounds, center, radius)
}
// R_GridInsertColumn / R_GridInsertRow: the inserted line is the
// average of its neighbours, with one point replaced; normals are
// made again. The lod error stored is never read back into a
// vertex, index or cull answer in these checks.
fn grid_insert_column(g: &mut Grid, column: usize, row: usize, point: V3, loderror: f32) {
    if g.width + 1 > 65 { return; }
    let (width, height) = (g.width + 1, g.height);
    let mut verts = Vec::with_capacity(width * height);
    for j in 0..height {
        for i in 0..width {
            if i == column {
                let a = g.verts[j * g.width + i - 1].xyz;
                let b = g.verts[j * g.width + i].xyz;
                let mut xyz = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2])];
                if j == row { xyz = point; }
                verts.push(Vert { xyz, normal: [0; 3] });
            } else {
                let old = if i < column { i } else { i - 1 };
                verts.push(g.verts[j * g.width + old]);
            }
        }
    }
    let mut width_lod_error = Vec::with_capacity(width);
    let mut old = 0;
    for i in 0..width {
        if i == column { width_lod_error.push(loderror); }
        else { width_lod_error.push(g.width_lod_error[old]); old += 1; }
    }
    mesh_normals(width, height, &mut verts);
    g.width = width;
    g.indexes = mesh_indexes(width, height);
    g.verts = verts;
    g.width_lod_error = width_lod_error;
}
fn grid_insert_row(g: &mut Grid, row: usize, column: usize, point: V3, loderror: f32) {
    if g.height + 1 > 65 { return; }
    let (width, height) = (g.width, g.height + 1);
    let mut verts = Vec::with_capacity(width * height);
    for i in 0..height {
        for j in 0..width {
            if i == row {
                let a = g.verts[(i - 1) * width + j].xyz;
                let b = g.verts[i * width + j].xyz;
                let mut xyz = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2])];
                if j == column { xyz = point; }
                verts.push(Vert { xyz, normal: [0; 3] });
            } else {
                let old = if i < row { i } else { i - 1 };
                verts.push(g.verts[old * width + j]);
            }
        }
    }
    let mut height_lod_error = Vec::with_capacity(height);
    let mut old = 0;
    for i in 0..height {
        if i == row { height_lod_error.push(loderror); }
        else { height_lod_error.push(g.height_lod_error[old]); old += 1; }
    }
    mesh_normals(width, height, &mut verts);
    g.height = height;
    g.indexes = mesh_indexes(width, height);
    g.verts = verts;
    g.height_lod_error = height_lod_error;
}
fn merged_width_points(g: &Grid, offset: usize) -> bool {
    for i in 1..g.width.saturating_sub(1) {
        for j in i + 1..g.width.saturating_sub(1) {
            let a = g.verts[i + offset].xyz;
            let b = g.verts[j + offset].xyz;
            if (a[0] - b[0]).abs() > 0.1 { continue; }
            if (a[1] - b[1]).abs() > 0.1 { continue; }
            if (a[2] - b[2]).abs() > 0.1 { continue; }
            return true;
        }
    }
    false
}
fn merged_height_points(g: &Grid, offset: usize) -> bool {
    for i in 1..g.height.saturating_sub(1) {
        for j in i + 1..g.height.saturating_sub(1) {
            let a = g.verts[g.width * i + offset].xyz;
            let b = g.verts[g.width * j + offset].xyz;
            if (a[0] - b[0]).abs() > 0.1 { continue; }
            if (a[1] - b[1]).abs() > 0.1 { continue; }
            if (a[2] - b[2]).abs() > 0.1 { continue; }
            return true;
        }
    }
    false
}
fn close(a: V3, b: V3) -> bool {
    (a[0] - b[0]).abs() <= 0.1 && (a[1] - b[1]).abs() <= 0.1 && (a[2] - b[2]).abs() <= 0.1
}
fn same_point(a: V3, b: V3) -> bool {
    (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01 && (a[2] - b[2]).abs() < 0.01
}
// One stitch of R_StitchPatches, in its order: the four edge
// directions of grid1, each forward then backward. Returns true
// when a column or row was inserted into grid2.
fn stitch_patches(surfs: &mut [Surf], g1num: usize, g2num: usize) -> bool {
    // Edges of grid1 as vertex index functions, with the lod
    // error table and merged test of each. The C code repeats
    // the same body eight times; the order is: top edge
    // forward, left/right edges forward, top edge backward,
    // side edges backward (each over both edges of the pair).
    #[derive(Clone, Copy)]
    enum Edge { Width(usize), Height(usize) } // offset kind: 0 first, 1 last
    let (w1, h1) = {
        let g = surfs[g1num].grid.as_ref().unwrap();
        (g.width, g.height)
    };
    let edge_len = |e: Edge| match e { Edge::Width(_) => w1, Edge::Height(_) => h1 };
    let edge_at = |surfs: &[Surf], e: Edge, k: usize| -> V3 {
        let g = surfs[g1num].grid.as_ref().unwrap();
        match e {
            Edge::Width(0) => g.verts[k].xyz,
            Edge::Width(_) => g.verts[(g.height - 1) * g.width + k].xyz,
            Edge::Height(0) => g.verts[g.width * k].xyz,
            Edge::Height(_) => g.verts[g.width * k + g.width - 1].xyz,
        }
    };
    let edge_error = |surfs: &[Surf], e: Edge, k: usize| -> f32 {
        let g = surfs[g1num].grid.as_ref().unwrap();
        let table = match e { Edge::Width(_) => &g.width_lod_error, Edge::Height(_) => &g.height_lod_error };
        // The backward passes read one past the end in C; the
        // value only lands in the inserted line's lod error.
        table.get(k).copied().unwrap_or(0.0)
    };
    let merged = |surfs: &[Surf], e: Edge| -> bool {
        let g = surfs[g1num].grid.as_ref().unwrap();
        match e {
            Edge::Width(0) => merged_width_points(g, 0),
            Edge::Width(_) => merged_width_points(g, (g.height - 1) * g.width),
            Edge::Height(0) => merged_height_points(g, 0),
            Edge::Height(_) => merged_height_points(g, g.width - 1),
        }
    };
    // (edge, backward)
    let passes = [
        (Edge::Width(0), false), (Edge::Width(1), false),
        (Edge::Height(0), false), (Edge::Height(1), false),
        (Edge::Width(0), true), (Edge::Width(1), true),
        (Edge::Height(0), true), (Edge::Height(1), true),
    ];
    // The C order groups by direction kind, not by edge: both
    // width edges forward, both height edges forward, both
    // width edges backward, both height edges backward. That
    // is the order above.
    for (edge, backward) in passes {
        if merged(surfs, edge) { continue; }
        let len = edge_len(edge);
        let mut ks: Vec<usize> = Vec::new();
        if backward {
            let mut k = len - 1;
            while k > 1 { ks.push(k); k -= 2; }
        } else {
            let mut k = 0;
            while k + 2 < len { ks.push(k); k += 2; }
        }
        for k in ks {
            let (a, b, mid, err) = if backward {
                (edge_at(surfs, edge, k), edge_at(surfs, edge, k - 2),
                 edge_at(surfs, edge, k - 1), edge_error(surfs, edge, k + 1))
            } else {
                (edge_at(surfs, edge, k), edge_at(surfs, edge, k + 2),
                 edge_at(surfs, edge, k + 1), edge_error(surfs, edge, k + 1))
            };
            // grid2 width edges, then height edges.
            for m in 0..2 {
                let (w2, h2) = {
                    let g = surfs[g2num].grid.as_ref().unwrap();
                    (g.width, g.height)
                };
                if w2 >= 65 { break; }
                let offset2 = if m == 1 { (h2 - 1) * w2 } else { 0 };
                for l in 0..w2 - 1 {
                    let (p, q) = {
                        let g = surfs[g2num].grid.as_ref().unwrap();
                        (g.verts[l + offset2].xyz, g.verts[l + 1 + offset2].xyz)
                    };
                    if !close(a, p) || !close(b, q) || same_point(p, q) { continue; }
                    let row = if m == 1 { h2 - 1 } else { 0 };
                    let g = surfs[g2num].grid.as_mut().unwrap();
                    grid_insert_column(g, l + 1, row, mid, err);
                    g.lod_stitched = false;
                    return true;
                }
            }
            for m in 0..2 {
                let (w2, h2) = {
                    let g = surfs[g2num].grid.as_ref().unwrap();
                    (g.width, g.height)
                };
                if h2 >= 65 { break; }
                let offset2 = if m == 1 { w2 - 1 } else { 0 };
                for l in 0..h2 - 1 {
                    let (p, q) = {
                        let g = surfs[g2num].grid.as_ref().unwrap();
                        (g.verts[w2 * l + offset2].xyz, g.verts[w2 * (l + 1) + offset2].xyz)
                    };
                    if !close(a, p) || !close(b, q) || same_point(p, q) { continue; }
                    let column = if m == 1 { w2 - 1 } else { 0 };
                    let g = surfs[g2num].grid.as_mut().unwrap();
                    grid_insert_row(g, l + 1, column, mid, err);
                    g.lod_stitched = false;
                    return true;
                }
            }
        }
    }
    false
}
fn stitch_all(surfs: &mut [Surf]) {
    loop {
        let mut stitched = false;
        for i in 0..surfs.len() {
            if surfs[i].kind != Kind::Grid { continue; }
            if surfs[i].grid.as_ref().unwrap().lod_stitched { continue; }
            surfs[i].grid.as_mut().unwrap().lod_stitched = true;
            stitched = true;
            // R_TryStitchingPatch
            let (lod_radius, lod_origin) = {
                let g = surfs[i].grid.as_ref().unwrap();
                (g.lod_radius, g.lod_origin)
            };
            for j in 0..surfs.len() {
                if surfs[j].kind != Kind::Grid { continue; }
                let g = surfs[j].grid.as_ref().unwrap();
                if g.lod_radius != lod_radius || g.lod_origin != lod_origin { continue; }
                while stitch_patches(surfs, i, j) {}
            }
        }
        if !stitched { break; }
    }
}

struct ShaderInfo2 { name: Vec<u8>, surface_flags: i32, contents: i32 }
struct MapData {
    shaders: Vec<ShaderInfo2>,
    surfaces: Vec<Surf>,
    models: Vec<formats::bsp::Model>,
    planes: Vec<formats::bsp::Plane>,
    nodes: Vec<formats::bsp::NodeInfo>,
    leaves: Vec<formats::bsp::LeafInfo>,
    leaf_surfaces: Vec<i32>,
    entities: Vec<u8>,
    light_grid: Vec<u8>,
    visibility: Vec<u8>,
}
// R_LoadSurfaces and friends, with the drivers' stubs: shader
// identity is the map shader number, tangents are not made,
// colors are not packed. subdivisions is r_subdivisions (4).
fn load_map(bytes: &[u8]) -> MapData {
    use formats::bsp::{Bsp, Lump};
    let bsp = Bsp::open(bytes).expect("a map");
    let shaders: Vec<ShaderInfo2> = bsp.records::<formats::bsp::ShaderInfo>(Lump::Shaders)
        .expect("shaders").iter().map(|s| ShaderInfo2 {
            name: s.name.iter().take_while(|&&c| c != 0).copied().collect(),
            surface_flags: s.surface_flags,
            contents: s.contents,
        }).collect();
    let draw_verts: Vec<formats::bsp::DrawVert> =
        bsp.records::<formats::bsp::DrawVert>(Lump::Vertices).expect("verts").iter().collect();
    let draw_indexes: Vec<i32> =
        bsp.records::<i32>(Lump::DrawIndexes).expect("indexes").iter().collect();
    let mut surfaces = Vec::new();
    for ds in bsp.records::<formats::bsp::FullSurface>(Lump::Surfaces).expect("surfaces").iter() {
        let fog_index = ds.fog_num + 1;
        let mut surf = Surf {
            kind: Kind::Skip, verts: Vec::new(), indexes: Vec::new(),
            cull_plane: None, cull_type: 0, bounds: clear_bounds(),
            center: [0.0; 3], radius: 0.0, fog_index,
            shader_num: ds.shader_num, default_shader: false, grid: None,
        };
        let vert_at = |i: i32| -> Vert {
            let dv = &draw_verts[i as usize];
            Vert { xyz: dv.xyz, normal: pack_normal(dv.normal) }
        };
        let copy_indexes = |num_verts: i32| -> Vec<u16> {
            let mut indexes = Vec::new();
            let mut i = 0;
            while i < ds.num_indexes {
                let tri = [0, 1, 2].map(|j| draw_indexes[(ds.first_index + i + j) as usize]);
                for &t in &tri {
                    if t >= num_verts { panic!("Bad index in face surface"); }
                }
                if tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2] {
                    indexes.extend(tri.iter().map(|&t| t as u16));
                }
                i += 3;
            }
            indexes
        };
        match ds.surface_type {
            2 => { // MST_PATCH, ParseMesh
                if shaders[ds.shader_num as usize].surface_flags & 0x80 != 0 {
                    surf.kind = Kind::Skip; // SURF_NODRAW
                } else {
                    let (width, height) = (ds.patch_width, ds.patch_height);
                    if width < 0 || width > 32 || height < 0 || height > 32 {
                        panic!("ParseMesh: bad size");
                    }
                    let control: Vec<render::GridVertex> = (0..width * height).map(|i| {
                        let dv = &draw_verts[(ds.first_vert + i) as usize];
                        render::GridVertex { xyz: dv.xyz, ..Default::default() }
                    }).collect();
                    let grid = render::PatchGrid::subdivide(&control, width as usize, 4.0);
                    let rows: Vec<Vec<Vert>> = grid.rows.iter().map(|row| row.iter()
                        .map(|v| Vert { xyz: v.xyz, normal: [0; 3] }).collect()).collect();
                    let mut g = grid_from_rows(rows, grid.errors);
                    let bounds = [ds.lightmap_vecs[0], ds.lightmap_vecs[1]];
                    g.lod_origin = scale(add(bounds[0], bounds[1]), 0.5);
                    g.lod_radius = length(sub(bounds[0], g.lod_origin));
                    let (cbounds, center, radius) = grid_bounds(&g);
                    surf.kind = Kind::Grid;
                    surf.cull_type = 1 | 2;
                    surf.bounds = cbounds;
                    surf.center = center;
                    surf.radius = radius;
                    surf.grid = Some(Box::new(g));
                }
            }
            3 => { // MST_TRIANGLE_SOUP, ParseTriSurf
                surf.kind = Kind::Triangles;
                surf.cull_type = 1;
                for i in 0..ds.num_verts {
                    let v = vert_at(ds.first_vert + i);
                    add_point(&mut surf.bounds, v.xyz);
                    surf.verts.push(v);
                }
                surf.indexes = copy_indexes(ds.num_verts);
            }
            1 => { // MST_PLANAR, ParseFace
                surf.default_shader = ds.num_verts > 64;
                let num_verts = ds.num_verts.min(64);
                surf.kind = Kind::Face;
                surf.cull_type = 4 | 1;
                for i in 0..num_verts {
                    let v = vert_at(ds.first_vert + i);
                    add_point(&mut surf.bounds, v.xyz);
                    surf.verts.push(v);
                }
                surf.indexes = copy_indexes(num_verts);
                let normal = ds.lightmap_vecs[2];
                let dist = dot(surf.verts[0].xyz, normal);
                surf.cull_plane = Some((normal, dist));
            }
            4 => { // MST_FLARE, ParseFlare
                surf.kind = Kind::Flare;
                surf.cull_type = 0;
                surf.center = ds.lightmap_origin;
            }
            _ => panic!("Bad surfaceType"),
        }
        surfaces.push(surf);
    }
    stitch_all(&mut surfaces);
    // R_FixSharedVertexLodError only moves lod errors, which no
    // answer here reads.
    MapData {
        shaders,
        surfaces,
        models: bsp.records::<formats::bsp::Model>(Lump::Models).expect("models").iter().collect(),
        planes: bsp.records::<formats::bsp::Plane>(Lump::Planes).expect("planes").iter().collect(),
        nodes: bsp.records::<formats::bsp::NodeInfo>(Lump::Nodes).expect("nodes").iter().collect(),
        leaves: bsp.records::<formats::bsp::LeafInfo>(Lump::Leaves).expect("leaves").iter().collect(),
        leaf_surfaces: bsp.records::<i32>(Lump::LeafSurfaces).expect("leaf surfaces").iter().collect(),
        entities: bsp.bytes(Lump::Entities).expect("entities").to_vec(),
        light_grid: bsp.bytes(Lump::LightGrid).expect("light grid").to_vec(),
        visibility: bsp.bytes(Lump::Visibility).expect("visibility").to_vec(),
    }
}
// COM_Parse, as R_LoadEntities uses it.
struct Tokens<'a> { data: &'a [u8], at: usize }
impl<'a> Tokens<'a> {
    fn next(&mut self) -> Vec<u8> {
        loop {
            while self.at < self.data.len() && self.data[self.at] <= b' ' {
                if self.data[self.at] == 0 { self.at = self.data.len(); break; }
                self.at += 1;
            }
            if self.at >= self.data.len() || self.data[self.at] == 0 {
                self.at = self.data.len();
                return Vec::new();
            }
            if self.data[self.at] == b'/' && self.data.get(self.at + 1) == Some(&b'/') {
                while self.at < self.data.len() && self.data[self.at] != 0 && self.data[self.at] != b'\n' {
                    self.at += 1;
                }
            } else if self.data[self.at] == b'/' && self.data.get(self.at + 1) == Some(&b'*') {
                self.at += 2;
                while self.at < self.data.len() && self.data[self.at] != 0
                    && !(self.data[self.at] == b'*' && self.data.get(self.at + 1) == Some(&b'/')) {
                    self.at += 1;
                }
                if self.at < self.data.len() && self.data[self.at] != 0 { self.at += 2; }
            } else {
                break;
            }
        }
        let mut token = Vec::new();
        if self.data[self.at] == b'"' {
            self.at += 1;
            loop {
                if self.at >= self.data.len() { break; }
                let c = self.data[self.at];
                self.at += 1;
                if c == b'"' || c == 0 { break; }
                if token.len() < 1023 { token.push(c); }
            }
            return token;
        }
        while self.at < self.data.len() && self.data[self.at] > 32 {
            if token.len() < 1023 { token.push(self.data[self.at]); }
            self.at += 1;
        }
        token
    }
}
fn sscanf_floats(value: &[u8], out: &mut [f32]) {
    let text = String::from_utf8_lossy(value);
    for (slot, word) in out.iter_mut().zip(text.split_whitespace()) {
        if let Ok(v) = word.parse::<f32>() { *slot = v; } else { break; }
    }
}
// R_LoadEntities: the worldspawn grid size, default 64 64 128.
fn grid_size(entities: &[u8]) -> V3 {
    let mut size = [64.0, 64.0, 128.0];
    let mut tokens = Tokens { data: entities, at: 0 };
    let token = tokens.next();
    if token != b"{" { return size; }
    loop {
        let key = tokens.next();
        if key.is_empty() || key == b"}" { break; }
        let value = tokens.next();
        if value.is_empty() || value == b"}" { break; }
        let lower: Vec<u8> = key.iter().map(|c| c.to_ascii_lowercase()).collect();
        if key.starts_with(b"vertexremapshader") {
            if !value.contains(&b';') { break; }
            continue;
        }
        if key.starts_with(b"remapshader") {
            if !value.contains(&b';') { break; }
            continue;
        }
        if lower == b"gridsize" {
            sscanf_floats(&value, &mut size);
            continue;
        }
    }
    size
}
