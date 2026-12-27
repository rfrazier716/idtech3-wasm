//! Light grid, Rust arm: render::LightGrid called natively,
//! with driver.c case generation and the tr_light_rust.c glue
//! around the crate made as the C glue made it. Faults 1-18
//! are faults.c, each in the entry point it sat in; fault 19
//! is stub.c, a library that does nothing.
//!
//! argv: fault queries map...
#![allow(dead_code)]
use std::io::Write;

const STUB: i32 = 19;

struct Hash { hash: u64, zero_is_zero: bool }
impl Hash {
    fn new() -> Self { Hash { hash: 14695981039346656037, zero_is_zero: false } }
    fn mix_word(&mut self, mut word: u32) {
        if word & 0x7fffffff > 0x7f800000 { word = 12345; }
        if self.zero_is_zero && word == 0x80000000 { word = 0; }
        self.hash = (self.hash ^ word as u64).wrapping_mul(1099511628211);
    }
    fn mix(&mut self, values: &[f32]) {
        for v in values { self.mix_word(v.to_bits()); }
    }
}

enum Light { None, Stub, Real(Box<render::LightGrid>) }

struct World {
    size: V3,
    origin: V3,
    inverse: V3,
    bounds: [i32; 3],
    grid: Light,
    surfaces: Vec<Surf>,
}

struct Drive {
    fault: i32,
    rng: Rng,
    sines: [f32; 1024],
    ambient_scale: f32,
    directed_scale: f32,
    out: std::io::BufWriter<std::io::Stdout>,
}
impl Drive {
    fn print(&mut self, text: &str) {
        self.out.write_all(text.as_bytes()).unwrap();
    }
    // idt3_rs_light_new, with faults 1-7 and the stub.
    fn make_grid(&self, origin: V3, cells: V3, count: [i32; 3],
                 samples: &[u8], fine: Option<&[[u16; 6]]>) -> Light {
        if self.fault == STUB { return Light::Stub; }
        let (mut origin, mut cells, mut count) = (origin, cells, count);
        let mut fine = fine;
        let mut samples = samples.to_vec();
        let mut sines = self.sines;
        match self.fault {
            1 => origin[1] += 1.0,
            2 => cells[2] *= 2.0,
            3 => count.swap(0, 1),
            4 => fine = None,
            5 => {
                for i in 0..1024 {
                    sines[i] = (i as f64 * 2.0 * std::f64::consts::PI / 1024.0).sin() as f32;
                }
            }
            6 => {
                let total = (count[0] * count[1] * count[2]) as usize;
                let mut i = 0;
                while i < total {
                    samples[i * 8 + 6] = samples[i * 8 + 6].wrapping_add(1);
                    i += 100;
                }
            }
            7 => return Light::None,
            _ => {}
        }
        if count.iter().any(|&n| n <= 0) { return Light::None; }
        let total = count.iter().product::<i32>() as usize;
        let samples: Vec<render::Sample> = (0..total).map(|i| {
            let s = &samples[i * 8..i * 8 + 8];
            let coarse = [[s[0] as u16, s[1] as u16, s[2] as u16],
                          [s[3] as u16, s[4] as u16, s[5] as u16]];
            let [ambient, directed] = match fine {
                Some(fine) => [[fine[i][0], fine[i][1], fine[i][2]],
                               [fine[i][3], fine[i][4], fine[i][5]]],
                None => coarse,
            };
            render::Sample { ambient, directed, angles: [s[6], s[7]] }
        }).collect();
        let spacing = render::Spacing {
            origin, cells_per_unit: cells, count: count.map(|n| n as u32),
        };
        let color_unit = if fine.is_some() { 257.0 } else { 1.0 };
        match render::LightGrid::new(spacing, samples.into_boxed_slice(), color_unit,
                                     std::array::from_fn(|i| sines[i * 4])) {
            Some(grid) => Light::Real(Box::new(grid)),
            None => Light::None,
        }
    }
    // R_LoadLightGrid: bounds from the model, overbright shift,
    // the hdr colors when asked. Prints the mismatch warning.
    fn load_light_grid(&mut self, size: V3, model_bounds: [V3; 2], lump: &[u8],
                       bright: i32, hdr: Option<&[f32]>) -> (V3, V3, [i32; 3], Light) {
        let inverse = [1.0 / size[0], 1.0 / size[1], 1.0 / size[2]];
        let mut origin = [0.0; 3];
        let mut maxs = [0.0; 3];
        let mut bounds = [0i32; 3];
        for i in 0..3 {
            origin[i] = size[i] * ((model_bounds[0][i] / size[i]) as f64).ceil() as f32;
            maxs[i] = size[i] * ((model_bounds[1][i] / size[i]) as f64).floor() as f32;
            bounds[i] = ((maxs[i] - origin[i]) / size[i] + 1.0) as i32;
        }
        let points = bounds[0] * bounds[1] * bounds[2];
        if lump.len() as i32 != points * 8 {
            self.print("WARNING: light grid mismatch\n");
            return (origin, inverse, bounds, Light::None);
        }
        let mut samples = lump.to_vec();
        for i in 0..points as usize {
            shift_bytes(&mut samples[i * 8..i * 8 + 4], bright);
            shift_bytes(&mut samples[i * 8 + 3..i * 8 + 7], bright);
        }
        let fine: Option<Vec<[u16; 6]>> = hdr.map(|colors| {
            assert_eq!(colors.len(), points as usize * 6, "hdr lightgrid size");
            (0..points as usize).map(|i| {
                let mut out = [0u16; 6];
                for half in 0..2 {
                    let mut c = [colors[i * 6 + half * 3], colors[i * 6 + half * 3 + 1],
                                 colors[i * 6 + half * 3 + 2], 1.0];
                    shift_floats(&mut c, bright);
                    for j in 0..3 {
                        out[half * 3 + j] = (c[j] * 65535.0 + 0.5) as u16;
                    }
                }
                out
            }).collect()
        });
        let grid = self.make_grid(origin, inverse, bounds, &samples, fine.as_deref());
        (origin, inverse, bounds, grid)
    }
    // idt3_rs_light_at, faults 8-11; the stub writes zero.
    fn light_at(&self, grid: &Light, point: V3) -> Option<render::Light> {
        match grid {
            Light::None => None,
            Light::Stub => Some(render::Light { ambient: [0.0; 3], directed: [0.0; 3], toward: [0.0; 3] }),
            Light::Real(grid) => {
                let beside = [point[0] + if self.fault == 8 { 0.25 } else { 0.0 }, point[1], point[2]];
                let mut light = grid.at(beside);
                if self.fault == 9 { light.ambient[2] = next_after(light.ambient[2], 1000.0); }
                if self.fault == 10 { light.directed[0] = next_after(light.directed[0], 1000.0); }
                if self.fault == 11 { light.toward = scale(light.toward, -1.0); }
                Some(light)
            }
        }
    }
    // SampleLight of the shim.
    fn sample_light(&self, world: &World, point: V3) -> Option<render::Light> {
        let mut light = self.light_at(&world.grid, point)?;
        light.ambient = scale(light.ambient, self.ambient_scale);
        light.directed = scale(light.directed, self.directed_scale);
        Some(light)
    }
    // R_LightDirForPoint; the stub writes nothing, so the
    // caller's buffer keeps what it had. Faults 12-13.
    fn light_dir(&self, world: &World, point: V3, normal: V3, toward: &mut V3) -> bool {
        match &world.grid {
            Light::None => false,
            Light::Stub => true,
            Light::Real(grid) => {
                *toward = grid.toward(point, normal);
                if self.fault == 12 { *toward = normal; }
                if self.fault == 13 && normal == *toward {
                    *toward = grid.at(point).toward;
                }
                true
            }
        }
    }
    // idt3_rs_light_add_lamps, faults 14-18; the stub does
    // nothing.
    fn add_lamps(&self, light: render::Light, least: f32, point: V3,
                 lamps: &[render::Lamp]) -> render::Light {
        if self.fault == STUB { return light; }
        let before = light;
        let mut least = least;
        let mut num = lamps.len();
        if self.fault == 14 { least = 0.0; }
        if self.fault == 15 && num > 0 { num -= 1; }
        if self.fault == 16 { num = 0; }
        let mut light = light.with_lamps(least, point, lamps[..num].iter().copied());
        if self.fault == 17 { light.toward = before.toward; }
        if self.fault == 18 {
            for i in 0..3 {
                light.ambient[i] = (before.ambient[i] + least).min(255.0);
            }
        }
        light
    }
    fn place(&mut self, world: &World) -> V3 {
        let kind = self.rng.random(10);
        let mut point = [0.0; 3];
        for i in 0..3 {
            let size = world.size[i];
            let extent = size * world.bounds[i] as f32;
            point[i] = if kind == 0 {
                world.origin[i] + size * self.rng.random((world.bounds[i] + 1) as u32) as i32 as f32
            } else if kind == 1 {
                world.origin[i] + self.rng.between(-2.0 * extent, 3.0 * extent)
            } else {
                world.origin[i] + self.rng.between(-size, extent)
            };
        }
        if self.rng.random(100) == 0 {
            let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30, 3e9, -3e9, 1e-40];
            let value = odd[self.rng.random(8) as usize];
            point[self.rng.random(3) as usize] = value;
        }
        point
    }
    fn guest(&mut self, world: &World, number: i32) {
        let sentinel = f32::from_bits(0x55555555);
        let mut answer = [sentinel; 9];
        let mut toward = [sentinel; 3];
        let point = self.place(world);
        let normal = direction(&mut self.rng);
        let mut hash = Hash::new();
        let known = match self.sample_light(world, point) {
            Some(light) => {
                answer[0..3].copy_from_slice(&light.ambient);
                answer[3..6].copy_from_slice(&light.directed);
                answer[6..9].copy_from_slice(&light.toward);
                1
            }
            None => 0,
        };
        hash.mix(&answer);
        self.print(&format!("point {} {} {:016x}", number, known, hash.hash));
        let mut hash = Hash::new();
        let known = self.light_dir(world, point, normal, &mut toward) as i32;
        hash.mix(&toward);
        self.print(&format!(" surface {} {:016x}\n", known, hash.hash));
    }
    fn entity(&mut self, world: &World, number: i32) {
        let origin = self.place(world);
        let lighting_origin = self.place(world);
        let axis = [direction(&mut self.rng), direction(&mut self.rng), direction(&mut self.rng)];
        let lighting_origin_flag = self.rng.random(3) == 0;
        let first_person = self.rng.random(3) == 0;
        let no_world = self.rng.random(5) == 0;
        let mut calculated = self.rng.random(50) == 0;
        let point = if lighting_origin_flag { lighting_origin } else { origin };
        let num_lamps = if self.rng.random(3) != 0 {
            self.rng.random(4)
        } else {
            self.rng.random(33)
        } as usize;
        let mut lamps = Vec::new();
        for _ in 0..num_lamps {
            let reach = if self.rng.random(6) != 0 { self.rng.between(1.0, 400.0) } else { 0.0 };
            let mut lamp = render::Lamp { at: [0.0; 3], color: [0.0; 3], radius: 0.0 };
            for j in 0..3 {
                lamp.at[j] = point[j] + self.rng.between(-reach, reach);
                lamp.color[j] = self.rng.between(0.0, 1.0);
            }
            let top = if self.rng.random(4) != 0 { 100.0 } else { 600.0 };
            lamp.radius = self.rng.between(0.0, top);
            lamps.push(lamp);
        }
        let debug = self.rng.random(8) == 0;
        let identity = 1.0f32 / (1 << self.rng.random(3)) as f32;
        let sun = direction(&mut self.rng);
        let mut ambient = [0.0; 3];
        let mut directed = [0.0; 3];
        let mut light_dir = [0.0; 3];
        let mut model_dir = [0.0; 3];
        if !calculated {
            calculated = true;
            let mut light = if no_world { None } else { self.sample_light(world, point) }
                .unwrap_or_else(|| render::Light {
                    ambient: [identity * 150.0; 3],
                    directed: [identity * 150.0; 3],
                    toward: sun,
                });
            light = self.add_lamps(light, identity * 32.0, point, &lamps);
            ambient = light.ambient;
            directed = light.directed;
            light_dir = light.toward;
            for i in 0..3 {
                model_dir[i] = dot(light.toward, axis[i]);
            }
            if debug && first_person {
                let mut max1 = ambient[0] as i32;
                if ambient[1] > max1 as f32 { max1 = ambient[1] as i32; }
                else if ambient[2] > max1 as f32 { max1 = ambient[2] as i32; }
                let mut max2 = directed[0] as i32;
                if directed[1] > max2 as f32 { max2 = directed[1] as i32; }
                else if directed[2] > max2 as f32 { max2 = directed[2] as i32; }
                self.print(&format!("amb:{}  dir:{}\n", max1, max2));
            }
        }
        let mut hash = Hash::new();
        hash.zero_is_zero = true;
        hash.mix(&ambient);
        hash.mix(&directed);
        hash.mix(&light_dir);
        hash.mix(&model_dir);
        self.print(&format!("entity {} lamps {} calculated {} {:016x}\n",
                            number, num_lamps, calculated as i32, hash.hash));
    }
    fn ask(&mut self, world: &World, name: &str, queries: i32) {
        self.print(&format!("{}: {} x {} x {}\n", name,
                            world.bounds[0], world.bounds[1], world.bounds[2]));
        for i in 0..queries {
            let scales = [0.6f32, 1.0, 1.0, 0.0, 2.5];
            self.ambient_scale = scales[self.rng.random(5) as usize];
            self.directed_scale = scales[self.rng.random(5) as usize];
            self.guest(world, i);
            self.entity(world, i);
        }
    }
    fn map(&mut self, path: &str, queries: i32) {
        let bytes = std::fs::read(path).expect("a map file");
        let map = load_map(&bytes);
        let size = grid_size(&map.entities);
        let model = &map.models[0];
        // bright 2, hdr 0 for maps.
        let (origin, inverse, bounds, grid) = self.load_light_grid(
            size, [model.mins, model.maxs], &map.light_grid, 2, None);
        let world = World { size, origin, inverse, bounds, grid, surfaces: map.surfaces };
        self.ask(&world, "map", queries);
        // R_CalcVertexLightDirs, done while the map loaded in C;
        // the answers do not depend on the questions, and the
        // scales it ran under (the last map's, or 0 at first)
        // do not reach the direction.
        for (i, surface) in world.surfaces.iter().enumerate() {
            if !matches!(surface.kind, Kind::Face | Kind::Grid | Kind::Triangles) { continue; }
            let mut hash = Hash::new();
            for vert in surface.verts() {
                let normal = unpack_normal(vert.normal);
                let mut toward = [0.0; 3];
                self.light_dir(&world, vert.xyz, normal, &mut toward);
                let packed = pack_normal(toward);
                for word in packed { hash.mix_word(word as i32 as u32); }
            }
            self.print(&format!("vertices {} {} {:016x}\n", i, surface.verts().len(), hash.hash));
        }
    }
    fn generated(&mut self, number: i32, queries: i32) {
        let walls = if number % 4 == 0 { 2 } else { 10 };
        let mut size = [0.0; 3];
        let mut model_bounds = [[0.0; 3]; 2];
        let mut count = 1i32;
        for i in 0..3 {
            let cells = if number % 5 == 0 && i == (number % 3) as usize {
                0
            } else {
                self.rng.random(9) as i32
            };
            let cell_size = if number % 3 != 0 {
                (64 << (i == 2) as i32) as f32
            } else {
                self.rng.between(10.0, 300.0)
            };
            let low = cell_size * (self.rng.random(20) as i32 - 10) as f32;
            size[i] = cell_size;
            model_bounds[0][i] = low - cell_size / 4.0;
            model_bounds[1][i] = low + cell_size * (cells as f32 + 0.25);
            count *= cells + 1;
        }
        let filelen = count * 8 + if number % 20 == 19 { 8 } else { 0 };
        let mut samples = vec![0u8; filelen as usize];
        for i in 0..filelen as usize {
            samples[i] = if self.rng.random(3) != 0 {
                self.rng.random(256) as u8
            } else {
                self.rng.random(8) as u8
            };
        }
        for i in 0..count as usize {
            if self.rng.random(walls) == 0 {
                samples[i * 8..i * 8 + 6].fill(0);
            }
        }
        let bright = self.rng.random(3) as i32;
        let hdr = number % 3 == 1;
        let colors: Option<Vec<f32>> = if hdr {
            let mut colors = vec![0.0f32; count as usize * 6];
            for i in 0..count as usize {
                if self.rng.random(walls) != 0 {
                    for j in 0..6 {
                        colors[i * 6 + j] = self.rng.between(0.0, 300.0);
                    }
                }
            }
            Some(colors)
        } else {
            None
        };
        let (origin, inverse, bounds, grid) = self.load_light_grid(
            size, model_bounds, &samples, bright, colors.as_deref());
        let world = World { size, origin, inverse, bounds, grid, surfaces: Vec::new() };
        self.ask(&world, if hdr { "generated hdr" } else { "generated" }, queries);
    }
}
fn shift_bytes(bytes: &mut [u8], shift: i32) {
    // R_ColorShiftLightingBytes; tr.overbrightBits is 0 here.
    let mut rgb = [bytes[0] as i32, bytes[1] as i32, bytes[2] as i32].map(|c| c << shift);
    if rgb[0] | rgb[1] | rgb[2] > 255 {
        let max = rgb[0].max(rgb[1]).max(rgb[2]);
        rgb = rgb.map(|c| c * 255 / max);
    }
    bytes[0] = rgb[0] as u8;
    bytes[1] = rgb[1] as u8;
    bytes[2] = rgb[2] as u8;
}
fn shift_floats(c: &mut [f32; 4], shift: i32) {
    let scale = (1 << shift) as f32 / 255.0;
    c[0] *= scale;
    c[1] *= scale;
    c[2] *= scale;
    if c[0] > 1.0 || c[1] > 1.0 || c[2] > 1.0 {
        let max = c[0].max(c[1]).max(c[2]);
        c[0] /= max;
        c[1] /= max;
        c[2] /= max;
    }
}
fn next_after(value: f32, toward: f32) -> f32 {
    if value < toward { value.next_up() }
    else if value > toward { value.next_down() }
    else { value }
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args[1].parse().unwrap();
    let queries: i32 = args[2].parse().unwrap();
    // tr.sinTable, as R_Init makes it.
    let sines = std::array::from_fn(|i| {
        let degrees = i as f32 * 360.0 / 1023.0;
        ((degrees as f64 * std::f64::consts::PI) / 180.0).sin() as f32
    });
    let mut drive = Drive {
        fault, rng: Rng(2463534242), sines,
        ambient_scale: 0.0, directed_scale: 0.0,
        out: std::io::BufWriter::new(std::io::stdout()),
    };
    for path in &args[3..] {
        drive.map(path, queries);
    }
    for i in 0..60 {
        drive.generated(i, queries / 10);
    }
    drive.print("done\n");
    drive.out.flush().unwrap();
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
