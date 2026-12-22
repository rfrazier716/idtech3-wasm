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
