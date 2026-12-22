//! The sky box: which rectangle of each of its six sides the sky surfaces of
//! a view cover. The renderer draws only that rectangle of each side (and of
//! the cloud layers over it).
use alloc::vec::Vec;

use crate::vector::{Vec3, dot, minus};

/// Planes cutting the view space into the six sides, as the box sees it.
const CLIP: [Vec3; 6] = [
    [1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, 1.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
];

/// For each side, which view axis is the picture's s, which its t, and which
/// the depth: 1 to 3 for x to z, negative for the reverse direction.
const ST: [[i8; 3]; 6] = [
    [-2, 3, 1],
    [2, 3, -1],
    [1, 3, 2],
    [-1, 3, -2],
    [-2, -1, 3],
    [-2, 1, -3],
];

/// A point this near a plane is on it.
const ON: f32 = 0.1;
/// Points nearer than this along the side's depth do not reach the picture.
const NEAREST: f32 = 0.001;

/// The covered rectangle of each side: `mins[0]`, `maxs[0]` hold s, `[1]` t;
/// a side nothing reaches keeps its start (9999 and -9999).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyReach {
    pub mins: [[f32; 6]; 2],
    pub maxs: [[f32; 6]; 2],
}

impl Default for SkyReach {
    fn default() -> Self {
        SkyReach {
            mins: [[9999.0; 6]; 2],
            maxs: [[-9999.0; 6]; 2],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Front,
    Back,
    On,
}

impl SkyReach {
    /// Adds a triangle whose corners are relative to the viewer.
    pub fn add_triangle(&mut self, corners: [Vec3; 3]) {
        self.clip(&corners, 0);
    }

    /// Adds the triangles of an indexed batch, relative to `eye`; a trailing
    /// partial triangle is ignored.
    pub fn add_batch(&mut self, eye: Vec3, positions: &[[f32; 4]], indexes: &[u16]) {
        for &[a, b, c] in indexes.as_chunks::<3>().0 {
            let corner = |i: u16| {
                let p = positions[usize::from(i)];
                minus([p[0], p[1], p[2]], eye)
            };
            self.add_triangle([corner(a), corner(b), corner(c)]);
        }
    }

    /// Cuts the polygon by the planes from `stage` on, in turn, and adds what
    /// is left of each piece to the side it lies in.
    fn clip(&mut self, polygon: &[Vec3], stage: usize) {
        let Some(&normal) = CLIP.get(stage) else {
            return self.add_piece(polygon);
        };
        let dists: Vec<f32> = polygon.iter().map(|&v| dot(v, normal)).collect();
        let sides: Vec<Side> = dists
            .iter()
            .map(|&d| {
                if d > ON {
                    Side::Front
                } else if d < -ON {
                    Side::Back
                } else {
                    Side::On
                }
            })
            .collect();
        if !sides.contains(&Side::Front) || !sides.contains(&Side::Back) {
            return self.clip(polygon, stage + 1);
        }
        let (mut front, mut back) = (Vec::new(), Vec::new());
        let n = polygon.len();
        for i in 0..n {
            let next = (i + 1) % n;
            let v = polygon[i];
            match sides[i] {
                Side::Front => front.push(v),
                Side::Back => back.push(v),
                Side::On => {
                    front.push(v);
                    back.push(v);
                }
            }
            if sides[i] == Side::On || sides[next] == Side::On || sides[next] == sides[i] {
                continue;
            }
            let d = dists[i] / (dists[i] - dists[next]);
            let w = polygon[next];
            let cut = [0, 1, 2].map(|j| v[j] + d * (w[j] - v[j]));
            front.push(cut);
            back.push(cut);
        }
        self.clip(&front, stage + 1);
        self.clip(&back, stage + 1);
    }

    /// A piece lies in one side, the one its summed direction points at most.
    fn add_piece(&mut self, piece: &[Vec3]) {
        let mut sum = [0.0f32; 3];
        for p in piece {
            sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]];
        }
        let a = sum.map(f32::abs);
        let side = if a[0] > a[1] && a[0] > a[2] {
            if sum[0] < 0.0 { 1 } else { 0 }
        } else if a[1] > a[2] && a[1] > a[0] {
            if sum[1] < 0.0 { 3 } else { 2 }
        } else if sum[2] < 0.0 {
            5
        } else {
            4
        };
        let pick = |p: &Vec3, axis: i8| {
            let v = p[usize::from(axis.unsigned_abs()) - 1];
            if axis < 0 { -v } else { v }
        };
        let [s_axis, t_axis, depth] = ST[side];
        for p in piece {
            let dv = pick(p, depth);
            if dv < NEAREST {
                continue;
            }
            let s = pick(p, s_axis) / dv;
            let t = pick(p, t_axis) / dv;
            if s < self.mins[0][side] {
                self.mins[0][side] = s;
            }
            if t < self.mins[1][side] {
                self.mins[1][side] = t;
            }
            if s > self.maxs[0][side] {
                self.maxs[0][side] = s;
            }
            if t > self.maxs[1][side] {
                self.maxs[1][side] = t;
            }
        }
    }
}

/// Where on a sky box side a grid position lies: the point in the view's
/// space, and the picture coordinate at it.
///
/// `s` and `t` run from -1 to 1 across the side; `side` is as in [`SkyReach`];
/// the box is `z_far / 1.75` from the eye (the corner of a cube inscribed in
/// the far plane). The picture coordinates are kept `edge` away from the
/// picture's border, to avoid a seam where it is filtered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyPoint {
    pub xyz: Vec3,
    pub st: [f32; 2],
}

/// Which of (s, t, box size) each view axis takes on each side, 1 to 3,
/// negative for reversed.
const AXES: [[i8; 3]; 6] = [
    [3, -1, 2],
    [-3, 1, 2],
    [1, 3, 2],
    [-1, -3, 2],
    [-2, -1, 3],
    [2, -1, -3],
];

impl SkyPoint {
    pub fn at(side: usize, s: f32, t: f32, z_far: f32, edge: (f32, f32)) -> SkyPoint {
        let size = (f64::from(z_far) / 1.75) as f32;
        let b = [s * size, t * size, size];
        let xyz = AXES[side].map(|k| {
            let v = b[usize::from(k.unsigned_abs()) - 1];
            if k < 0 { -v } else { v }
        });
        let unit = |v: f32| {
            let v = ((v + 1.0) as f64 * 0.5) as f32;
            if v < edge.0 {
                edge.0
            } else if v > edge.1 {
                edge.1
            } else {
                v
            }
        };
        let st = [unit(s), (1.0 - f64::from(unit(t))) as f32];
        SkyPoint { xyz, st }
    }
}

/// Grid steps from the middle of a sky box side to its edge; a side has
/// `2 * HALF + 1` grid positions each way.
const HALF: i32 = 4;
/// Grid positions across a side.
pub const SKY_GRID: usize = 2 * HALF as usize + 1;

/// The picture coordinate of the cloud layer at each grid position of each
/// side, indexed `[side][t][s]`; worked out once per sky material.
pub type CloudCoords = [[[[f32; 2]; SKY_GRID]; SKY_GRID]; 6];

/// The cloud layer's picture coordinate at every grid position of every sky
/// box side, for a cloud layer `height` above a world of radius 4096: where
/// the line from the eye through the grid position meets the layer (a sphere
/// concentric with the world, eye at the surface), and the angles of that
/// point from the world's axes. Done once per sky material, on a view whose
/// far plane is 1024. `sqrt` and `acos` are the platform's, as the original's
/// were.
///
/// The arithmetic is kept in the precision the original had (single steps,
/// the root and the quotient in double), so the table is bit for bit the same.
pub fn cloud_coords(
    height: f32,
    sqrt: impl Fn(f64) -> f64,
    acos: impl Fn(f64) -> f64,
) -> CloudCoords {
    const RADIUS: f32 = 4096.0;
    let sq = |a: f32| a * a;
    let mut out = [[[[0.0f32; 2]; SKY_GRID]; SKY_GRID]; 6];
    for (side, rows) in out.iter_mut().enumerate() {
        for (t, row) in rows.iter_mut().enumerate() {
            for (s, cell) in row.iter_mut().enumerate() {
                let step = HALF as f32;
                let at = |i: usize| (i as i32 - HALF) as f32 / step;
                let sky = SkyPoint::at(side, at(s), at(t), 1024.0, (0.0, 1.0)).xyz;
                let dot = sky[0] * sky[0] + sky[1] * sky[1] + sky[2] * sky[2];
                let under = sq(sky[2]) * sq(RADIUS)
                    + 2.0 * sq(sky[0]) * RADIUS * height
                    + sq(sky[0]) * sq(height)
                    + 2.0 * sq(sky[1]) * RADIUS * height
                    + sq(sky[1]) * sq(height)
                    + 2.0 * sq(sky[2]) * RADIUS * height
                    + sq(sky[2]) * sq(height);
                let along = f64::from(-2.0 * sky[2] * RADIUS) + 2.0 * sqrt(f64::from(under));
                let p = (f64::from(1.0 / (2.0 * dot)) * along) as f32;
                let mut v = sky.map(|c| c * p);
                v[2] += RADIUS;
                let length = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
                if length != 0.0 {
                    let inverse = 1.0 / (sqrt(f64::from(length)) as f32);
                    v = v.map(|c| c * inverse);
                }
                *cell = [angle(v[0], &acos), angle(v[1], &acos)];
            }
        }
    }
    out
}

/// The angle whose cosine is `c`, kept within 0 to pi (a NaN stays one).
fn angle(c: f32, acos: &impl Fn(f64) -> f64) -> f32 {
    let a = acos(f64::from(c));
    if a > core::f64::consts::PI || a < -core::f64::consts::PI {
        core::f64::consts::PI as f32
    } else {
        a as f32
    }
}

/// The grid positions of one side to draw, both ends included, -4 to 4.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSpan {
    pub s: [i32; 2],
    pub t: [i32; 2],
}

impl GridSpan {
    fn width(&self) -> usize {
        (self.s[1] - self.s[0] + 1) as usize
    }
    fn height(&self) -> usize {
        (self.t[1] - self.t[0] + 1) as usize
    }
}

/// Whole numbers below and above `x`; not-a-number stays so. `core` has
/// neither.
fn floor(x: f32) -> f32 {
    // From 2^23 on a float has no fraction left.
    if x.is_nan() || x.abs() >= 8_388_608.0 {
        return x;
    }
    let whole = x as i32 as f32;
    // A whole number stays itself, signed zero included (as C's floor).
    if whole == x {
        x
    } else if whole > x {
        whole - 1.0
    } else {
        whole
    }
}

fn ceil(x: f32) -> f32 {
    -floor(-x)
}

impl SkyReach {
    /// Widens what the view covers of `side` out to whole grid steps, and
    /// keeps the widened rectangle (later cloud layers start from it). Gives
    /// the grid positions to draw, or nothing when the side is not covered.
    pub fn grid(&mut self, side: usize) -> Option<GridSpan> {
        let step = HALF as f32;
        for axis in 0..2 {
            self.mins[axis][side] = floor(self.mins[axis][side] * step) / step;
            self.maxs[axis][side] = ceil(self.maxs[axis][side] * step) / step;
        }
        let covered = |axis: usize| self.mins[axis][side] < self.maxs[axis][side];
        if !covered(0) || !covered(1) {
            return None;
        }
        // Whole numbers by now, so the Wasm build's rounding is a plain cut.
        let at = |v: f32| ((v * step) as i32).clamp(-HALF, HALF);
        Some(GridSpan {
            s: [at(self.mins[0][side]), at(self.maxs[0][side])],
            t: [at(self.mins[1][side]), at(self.maxs[1][side])],
        })
    }
}

/// The cloud layer's vertices would go past what the batch holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchFull;

/// Where one cloud layer of a sky goes into the draw batch.
pub struct CloudBatch<'a> {
    /// How many vertices the batch already holds (indexes count from it).
    pub first: u32,
    /// Free vertex room left in the batch; reaching it is an error.
    pub room: usize,
    /// Four floats per position; the fourth is never written.
    pub positions: &'a mut [[f32; 4]],
    pub st: &'a mut [[f32; 2]],
    pub indexes: &'a mut [u16],
}

impl SkyReach {
    /// Puts one cloud layer, as seen from `eye`, into `batch`: every grid
    /// position of the covered part of the five upper sides (never the
    /// bottom) on the sky box of a view reaching `z_far`, with its cloud
    /// coordinate. Only the first layer adds indexes (`with_indexes`): the
    /// later layers are passes over the same triangles. Gives how many
    /// vertices and indexes went in.
    pub fn clouds(
        &mut self,
        coords: &CloudCoords,
        eye: Vec3,
        z_far: f32,
        with_indexes: bool,
        batch: &mut CloudBatch<'_>,
    ) -> Result<(usize, usize), BatchFull> {
        let spans: [Option<GridSpan>; 5] = core::array::from_fn(|side| self.grid(side));
        let vertices: usize = spans.iter().flatten().map(|g| g.width() * g.height()).sum();
        let indexes: usize = if with_indexes {
            spans
                .iter()
                .flatten()
                .map(|g| 6 * (g.width() - 1) * (g.height() - 1))
                .sum()
        } else {
            0
        };
        if vertices > 0 && vertices >= batch.room
            || vertices > batch.positions.len().min(batch.st.len())
            || indexes > batch.indexes.len()
        {
            return Err(BatchFull);
        }
        let (mut v, mut n) = (0usize, 0usize);
        let step = HALF as f32;
        for (side, span) in spans.iter().enumerate() {
            let Some(span) = span else { continue };
            let start = batch.first + v as u32;
            for t in span.t[0]..=span.t[1] {
                for s in span.s[0]..=span.s[1] {
                    let p = SkyPoint::at(side, s as f32 / step, t as f32 / step, z_far, (0.0, 1.0));
                    let at = batch.positions[v].as_mut_slice();
                    at[..3]
                        .copy_from_slice(&core::array::from_fn::<f32, 3, _>(|j| p.xyz[j] + eye[j]));
                    batch.st[v] = coords[side][(t + HALF) as usize][(s + HALF) as usize];
                    v += 1;
                }
            }
            if !with_indexes {
                continue;
            }
            let w = span.width() as u32;
            let corner = |s: usize, t: usize| (start + s as u32 + t as u32 * w) as u16;
            for t in 0..span.height() - 1 {
                for s in 0..span.width() - 1 {
                    let quad = [
                        corner(s, t),
                        corner(s, t + 1),
                        corner(s + 1, t),
                        corner(s, t + 1),
                        corner(s + 1, t + 1),
                        corner(s + 1, t),
                    ];
                    batch.indexes[n..n + 6].copy_from_slice(&quad);
                    n += 6;
                }
            }
        }
        Ok((v, n))
    }
}
