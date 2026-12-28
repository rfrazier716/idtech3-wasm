//! Traces against one oriented box: a box with its own axes, placed anywhere.
//!
//! This is the pure kernel under entity hit boxes. It knows nothing about
//! entities, contents, surface flags, or which part of a body a box is: the
//! server layer wraps a hit into its own trace record.
//!
//! # Box space
//!
//! `axes[i]` is box axis `i` written in world coordinates. A world point `p`
//! has box coordinate `i` equal to `(p - center) · axes[i]` (the rotation from
//! world to box space, [`Vec3::turned`]). The box is every point whose box
//! coordinates satisfy `|coordinate i| <= half[i]`.
//!
//! # Preconditions
//!
//! The kernel assumes, and does not check, that:
//!
//! - every value is finite;
//! - `axes` is orthonormal to `f32` rounding (unit length, mutually
//!   perpendicular, right-handed or not);
//! - every `half` component is positive (very small is fine);
//! - the query box has `mins <= maxs` on every axis.
//!
//! The server validates boxes when it links them. Results for inputs that
//! break these rules are unspecified.
//!
//! # Trace rule
//!
//! [`OrientedBox::trace`] moves a query box from `start` to `end`:
//!
//! 1. **Centering.** The query box is centered as brush sweeps center it
//!    ([`Bounds::centered`]: `offset = (mins + maxs) * 0.5` with a 64-bit
//!    intermediate, and `q = maxs - offset`). The moving point is
//!    `start + offset` to `end + offset`.
//! 2. **Growing.** Half extents grow by the reach of the query box along each
//!    box axis: `H[i] = half[i] + Σj |axes[i][j]| * q[j]`, summed for
//!    `j = 0, 1, 2` in that order. A point trace (`mins == maxs == 0`) has
//!    `q = 0` and tests the box itself, exactly. With no rotation (axes equal
//!    to the world axes, or any signed permutation of them) the grown box is
//!    exactly the set of positions where the two boxes touch. With rotation
//!    it contains that set, so a swept box never misses a real contact, and
//!    may hit slightly early near edges and corners, where the grown box
//!    sticks out past the true contact shape.
//! 3. **Six faces.** In box space the moving point goes from `s` to `e`. The
//!    faces are visited in the order `+axes[0]`, `-axes[0]`, `+axes[1]`,
//!    `-axes[1]`, `+axes[2]`, `-axes[2]`. For face `sign * axes[i]`,
//!    `d1 = sign * s[i] - H[i]` and `d2 = sign * e[i] - H[i]`: distances
//!    outside that face at the start and at the end.
//! 4. **Starting inside.** If `d1 <= 0` for all six faces (a start on the
//!    surface counts as inside), the result is a hit with `fraction` 0,
//!    `start_solid` set, `end_pos == start`, and `normal` pointing back
//!    along the trace: `(start - end)` normalized, or zero when
//!    `start == end`. This differs from brush sweeps, which leave the
//!    fraction alone when a trace starts inside a brush and gets out.
//! 5. **Early stop.** Otherwise each face is clipped exactly as brush sides
//!    are, with `CLIP_EPSILON = 0.125` and a 64-bit intermediate:
//!    - if `d1 > 0` and (`d2 >= 0.125` or `d2 >= d1`), there is no hit;
//!    - if `d1 <= 0` and `d2 <= 0`, the face does not limit the trace;
//!    - if `d1 > d2`, the trace enters through this face at
//!      `f = (d1 - 0.125) / (d1 - d2)`, raised to 0 if negative; the enter
//!      fraction is the largest such `f`, and on a tie the earlier face in
//!      the order above keeps it;
//!    - otherwise the trace leaves through this face at
//!      `f = (d1 + 0.125) / (d1 - d2)`, lowered to 1 if above it; the leave
//!      fraction is the smallest such `f`, starting from 1.
//!
//!    The trace hits if the enter fraction is below the leave fraction. The
//!    stop is measured along the face normal: when the enter fraction is not
//!    raised to 0, the moving point stops 0.125 units in front of the
//!    entering face (of the grown box), not 0.125 units back along the
//!    trace. As with brushes, a trace that ends within 0.125 units in front
//!    of a face it is approaching hits that face, and a trace that only runs
//!    parallel to a face within 0.125 units of it misses.
//! 6. **Result of a hit.** `fraction` is the enter fraction, in `[0, 1)`.
//!    `end_pos` is `start.toward(end, fraction)` on the caller's `start` and
//!    `end` (the query box's own position, not the centered point), the same
//!    formula brush sweeps use. `normal` is the entering face's outward
//!    normal in world space, `sign * axes[i]`. `start_solid` is false.
//!
//! # Defined edge cases
//!
//! - **Zero length, outside:** every face has `d1 == d2`; one is positive,
//!   so there is no hit, including inside the 0.125 band.
//! - **Zero length, inside:** a start-inside hit with a zero normal.
//! - **Parallel to a face, along an edge, through a corner:** decided by the
//!   rules above. A face whose plane holds the whole segment has
//!   `d1 == d2 == 0` and does not limit the trace. A corner reached through
//!   three faces at once reports the earliest of them in face order.
//! - **Very thin boxes:** no division is by zero. Entering requires
//!   `d1 > d2` and leaving requires `d1 < 0 < d2`, so `d1 - d2` is never 0
//!   where it divides, and no step produces NaN from finite inputs.
//!
//! # Bounding box
//!
//! [`OrientedBox::bounds`] is the smallest world axis-aligned box holding the
//! oriented box: along world axis `j`, the reach from the center is
//! `Σi |axes[i][j]| * half[i]` (summed for `i = 0, 1, 2` in that order), the
//! rotation matrix with every entry made positive times the half extents.
use crate::vector::{Bounds, Vec3};

/// One box with its own orientation.
///
/// See the module docs for box space and the preconditions on each field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrientedBox {
    /// Center of the box, in world coordinates.
    pub center: Vec3,
    /// Box axes 0, 1, 2, each written in world coordinates. Orthonormal.
    pub axes: [Vec3; 3],
    /// Half the size of the box along each of its own axes. Positive.
    pub half: Vec3,
}

/// Where a trace met an [`OrientedBox`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrientedHit {
    /// How far along the trace it stopped, in `[0, 1)`. 0 when it started
    /// inside.
    pub fraction: f32,
    /// Position of the query box when it stopped:
    /// `start.toward(end, fraction)`.
    pub end_pos: Vec3,
    /// Outward world normal of the face it entered through. When it started
    /// inside: back along the trace, unit length, or zero for a zero-length
    /// trace.
    pub normal: Vec3,
    /// The trace started inside the (grown) box.
    pub start_solid: bool,
}

impl OrientedBox {
    /// Moves a query box with extents `query` (relative to its position,
    /// like a brush sweep's bounds) from `start` to `end` and reports where
    /// it first meets this box, following the module's trace rule.
    ///
    /// `None` means the trace runs its whole length without a hit.
    pub fn trace(&self, start: Vec3, end: Vec3, query: Bounds) -> Option<OrientedHit> {
        const CLIP_EPSILON: f64 = 0.125;

        let (offset, q) = query.centered();
        let q = q.maxs;
        let s = (start + offset - self.center).turned(&self.axes);
        let e = (end + offset - self.center).turned(&self.axes);
        let grown: [f32; 3] = core::array::from_fn(|i| {
            let axis = self.axes[i];
            self.half[i] + axis[0].abs() * q[0] + axis[1].abs() * q[1] + axis[2].abs() * q[2]
        });

        // Distances outside each face at the start and end, in face order.
        let faces: [(f32, f32, usize, f32); 6] = core::array::from_fn(|f| {
            let (i, sign) = (f / 2, if f % 2 == 0 { 1.0 } else { -1.0 });
            (sign * s[i] - grown[i], sign * e[i] - grown[i], i, sign)
        });

        if faces.iter().all(|&(d1, _, _, _)| d1 <= 0.0) {
            let (back, _) = (start - end).normalized();
            return Some(OrientedHit {
                fraction: 0.0,
                end_pos: start,
                normal: back,
                start_solid: true,
            });
        }

        let mut enter = -1.0_f64;
        let mut leave = 1.0_f64;
        let mut entered = None;
        for &(d1, d2, i, sign) in &faces {
            let (d1, d2) = (f64::from(d1), f64::from(d2));
            if d1 > 0.0 && (d2 >= CLIP_EPSILON || d2 >= d1) {
                return None;
            }
            if d1 <= 0.0 && d2 <= 0.0 {
                continue;
            }
            if d1 > d2 {
                let f = ((d1 - CLIP_EPSILON) / (d1 - d2)).max(0.0);
                if f > enter {
                    enter = f;
                    entered = Some((i, sign));
                }
            } else {
                let f = ((d1 + CLIP_EPSILON) / (d1 - d2)).min(1.0);
                if f < leave {
                    leave = f;
                }
            }
        }
        let (i, sign) = entered?;
        if enter >= leave {
            return None;
        }
        let fraction = enter as f32;
        Some(OrientedHit {
            fraction,
            end_pos: start.toward(end, fraction),
            normal: self.axes[i] * sign,
            start_solid: false,
        })
    }

    /// The exact world bounding box: `center ± reach`, with reach along
    /// world axis `j` equal to `Σi |axes[i][j]| * half[i]`.
    pub fn bounds(&self) -> Bounds {
        let reach = Vec3(core::array::from_fn(|j| {
            self.axes[0][j].abs() * self.half[0]
                + self.axes[1][j].abs() * self.half[1]
                + self.axes[2][j].abs() * self.half[2]
        }));
        Bounds {
            mins: self.center - reach,
            maxs: self.center + reach,
        }
    }
}

#[cfg(test)]
mod tests {
    //! The reference below is independent of the kernel:
    //!
    //! - It never maps a point into box space. It builds the eight world
    //!   corners from `center + Σ ±half[i] * axes[i]` (box to world), derives
    //!   each face plane from those corners with a cross product of two edges,
    //!   and orients it away from the corner average. So it shares no
    //!   transform with the kernel's world-to-box rotation, and a kernel that
    //!   applies the inverse rotation disagrees with it.
    //! - It works in `f64` on those world planes, with its own vector helpers,
    //!   not `Vec3`'s.
    //! - The early-stop rule it applies is checked against plain geometry
    //!   (dense sampling plus bisection on a point-in-box predicate) by
    //!   `reference_rule_agrees_with_brute_force_geometry`, which runs
    //!   without the kernel.
    //! - Swept boxes are checked against a separating-axis overlap test of
    //!   the two boxes, which knows nothing about grown extents.
    //!
    //! Tests that call the kernel are ignored until the kernel bodies exist.
    extern crate std;

    use super::*;
    use std::format;

    const EPS: f64 = 0.125;
    /// Cases whose outcome turns on a value closer than this to a decision
    /// threshold are skipped in fuzz comparisons (f32 kernel vs f64 reference).
    const AMBIGUOUS: f64 = 0.01;
    const SEED: u64 = 0x5eed_0b0b_1e55_0001;

    type V = [f64; 3];

    fn add(a: V, b: V) -> V {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }
    fn sub(a: V, b: V) -> V {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    fn scale(a: V, s: f64) -> V {
        [a[0] * s, a[1] * s, a[2] * s]
    }
    fn dot(a: V, b: V) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn cross(a: V, b: V) -> V {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    fn norm(a: V) -> f64 {
        dot(a, a).sqrt()
    }
    fn lerp(a: V, b: V, t: f64) -> V {
        add(a, scale(sub(b, a), t))
    }
    fn wide(v: Vec3) -> V {
        [f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]
    }
    fn narrow(v: V) -> Vec3 {
        Vec3([v[0] as f32, v[1] as f32, v[2] as f32])
    }

    // ---------- seeded PRNG (splitmix64) ----------

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }
        /// Uniform in `[0, 1)`.
        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }
        fn log_range(&mut self, lo: f64, hi: f64) -> f64 {
            (lo.ln() + (hi.ln() - lo.ln()) * self.unit()).exp()
        }
        fn chance(&mut self, p: f64) -> bool {
            self.unit() < p
        }
        fn direction(&mut self) -> V {
            loop {
                let v = [
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                ];
                let n = norm(v);
                if n > 0.1 && n <= 1.0 {
                    return scale(v, 1.0 / n);
                }
            }
        }
        /// A uniformly random rotation, as box axes in world coordinates.
        fn rotation(&mut self) -> [Vec3; 3] {
            loop {
                let q = [
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                ];
                let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
                if n > 0.1 && n <= 1.0 {
                    return axes_from_quat([q[0] / n, q[1] / n, q[2] / n, q[3] / n]);
                }
            }
        }
        /// One of the 48 rotations and reflections that map world axes onto
        /// world axes.
        fn signed_permutation(&mut self) -> [Vec3; 3] {
            const PERMS: [[usize; 3]; 6] = [
                [0, 1, 2],
                [0, 2, 1],
                [1, 0, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0],
            ];
            let perm = PERMS[(self.next() % 6) as usize];
            core::array::from_fn(|i| {
                let sign = if self.chance(0.5) { 1.0 } else { -1.0 };
                Vec3::unit(perm[i], sign)
            })
        }
    }

    /// Box axes (columns of the rotation matrix) from a unit quaternion
    /// `x, y, z, w`.
    fn axes_from_quat([x, y, z, w]: [f64; 4]) -> [Vec3; 3] {
        let r = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        core::array::from_fn(|i| narrow([r[0][i], r[1][i], r[2][i]]))
    }

    fn yaw(degrees: f64) -> [Vec3; 3] {
        let (s, c) = degrees.to_radians().sin_cos();
        [
            narrow([c, s, 0.0]),
            narrow([-s, c, 0.0]),
            narrow([0.0, 0.0, 1.0]),
        ]
    }

    const IDENTITY: [Vec3; 3] = [
        Vec3([1.0, 0.0, 0.0]),
        Vec3([0.0, 1.0, 0.0]),
        Vec3([0.0, 0.0, 1.0]),
    ];

    fn point() -> Bounds {
        Bounds::default()
    }

    fn cube(q: f32) -> Bounds {
        Bounds {
            mins: Vec3([-q; 3]),
            maxs: Vec3([q; 3]),
        }
    }

    // ---------- reference geometry ----------

    /// World point at box coordinates `s` (box to world, the direction the
    /// kernel never takes).
    fn world_of(b: &OrientedBox, s: V) -> V {
        let mut p = wide(b.center);
        for (i, &coord) in s.iter().enumerate() {
            p = add(p, scale(wide(b.axes[i]), coord));
        }
        p
    }

    /// Corner `k`: bit `i` of `k` set means `+half[i]`, clear means `-half[i]`.
    fn corner(b: &OrientedBox, k: usize) -> V {
        let s = core::array::from_fn(|i| {
            let h = f64::from(b.half[i]);
            if k & (1 << i) != 0 { h } else { -h }
        });
        world_of(b, s)
    }

    #[derive(Clone, Copy, Debug)]
    struct Face {
        /// Outward unit normal.
        n: V,
        /// A point on the face (its center).
        p: V,
    }

    impl Face {
        fn dist(&self, x: V) -> f64 {
            dot(self.n, sub(x, self.p))
        }
    }

    /// The six face planes, derived from the eight corners, in the kernel's
    /// face order: `+axes[0]`, `-axes[0]`, `+axes[1]`, ...
    fn faces(b: &OrientedBox) -> [Face; 6] {
        let corners: [V; 8] = core::array::from_fn(|k| corner(b, k));
        let middle = scale(corners.iter().fold([0.0; 3], |a, &c| add(a, c)), 0.125);
        core::array::from_fn(|f| {
            let axis = f / 2;
            let positive = f % 2 == 0;
            let (j, k) = ((axis + 1) % 3, (axis + 2) % 3);
            let base = if positive { 1 << axis } else { 0 };
            let c0 = corners[base];
            let e1 = sub(corners[base | (1 << j)], c0);
            let e2 = sub(corners[base | (1 << k)], c0);
            let mut n = cross(e1, e2);
            n = scale(n, 1.0 / norm(n));
            let p = scale(
                add(
                    add(c0, corners[base | (1 << j)]),
                    add(
                        corners[base | (1 << k)],
                        corners[base | (1 << j) | (1 << k)],
                    ),
                ),
                0.25,
            );
            if dot(n, sub(p, middle)) < 0.0 {
                n = scale(n, -1.0);
            }
            Face { n, p }
        })
    }

    /// Largest signed distance outside any face: `<= 0` inside the box.
    fn outside(faces: &[Face; 6], x: V) -> f64 {
        faces
            .iter()
            .map(|f| f.dist(x))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    fn inside(faces: &[Face; 6], x: V) -> bool {
        outside(faces, x) <= 0.0
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Outcome {
        Miss,
        StartSolid,
        Hit { fraction: f64, face: usize },
    }

    #[derive(Clone, Copy, Debug)]
    struct Expected {
        outcome: Outcome,
        /// Closest any input came to a decision threshold, in world units.
        margin: f64,
        /// For a hit: `d1 - d2` of the entering face (perpendicular travel).
        travel: f64,
        /// For a hit: how far, in world units along the entering normal, the
        /// runner-up face's enter fraction is from the winner's.
        tie_gap: f64,
    }

    /// The module's trace rule for a point, evaluated in `f64` on the
    /// corner-derived world planes.
    fn expected_point_trace(b: &OrientedBox, start: V, end: V) -> Expected {
        let faces = faces(b);
        let d: [(f64, f64); 6] = faces.map(|f| (f.dist(start), f.dist(end)));
        let mut margin = f64::INFINITY;
        for &(d1, d2) in &d {
            margin = margin.min(d1.abs()).min(d2.abs());
            if d1 > 0.0 {
                margin = margin.min((d2 - EPS).abs());
            }
        }
        let mut result = Expected {
            outcome: Outcome::Miss,
            margin,
            travel: 0.0,
            tie_gap: f64::INFINITY,
        };
        if d.iter().all(|&(d1, _)| d1 <= 0.0) {
            result.outcome = Outcome::StartSolid;
            return result;
        }
        let mut enter = -1.0_f64;
        let mut runner_up = -1.0_f64;
        let mut leave = 1.0_f64;
        let mut entered = None;
        for (i, &(d1, d2)) in d.iter().enumerate() {
            if d1 > 0.0 && (d2 >= EPS || d2 >= d1) {
                return result;
            }
            if d1 <= 0.0 && d2 <= 0.0 {
                continue;
            }
            if d1 > d2 {
                let f = ((d1 - EPS) / (d1 - d2)).max(0.0);
                if f > enter {
                    runner_up = enter;
                    enter = f;
                    entered = Some((i, d1 - d2));
                } else if f > runner_up {
                    runner_up = f;
                }
            } else {
                leave = leave.min(((d1 + EPS) / (d1 - d2)).min(1.0));
            }
        }
        let length = norm(sub(end, start));
        result.margin = result.margin.min((leave - enter).abs() * length);
        if let Some((face, travel)) = entered
            && enter < leave
        {
            result.outcome = Outcome::Hit {
                fraction: enter,
                face,
            };
            result.travel = travel;
            result.tie_gap = (enter - runner_up) * travel;
        }
        result
    }

    /// First time the segment is inside the box, by dense sampling then
    /// bisection on the point-in-box predicate.
    fn brute_first_contact(faces: &[Face; 6], start: V, end: V, samples: usize) -> Option<f64> {
        if inside(faces, start) {
            return Some(0.0);
        }
        let mut previous = 0.0;
        for k in 1..=samples {
            let t = k as f64 / samples as f64;
            if inside(faces, lerp(start, end, t)) {
                let (mut lo, mut hi) = (previous, t);
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if inside(faces, lerp(start, end, mid)) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                return Some(hi);
            }
            previous = t;
        }
        None
    }

    /// Deepest the segment gets inside the box (`-outside`), sampled.
    fn brute_deepest(faces: &[Face; 6], start: V, end: V, samples: usize) -> f64 {
        (0..=samples)
            .map(|k| -outside(faces, lerp(start, end, k as f64 / samples as f64)))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// Separating-axis overlap depth between the oriented box and a world
    /// axis-aligned box with center `c` and half extents `q`. Positive means
    /// they overlap by at least that much along every candidate axis.
    fn sat_depth(b: &OrientedBox, c: V, q: V) -> f64 {
        let a: [V; 3] = core::array::from_fn(|i| wide(b.axes[i]));
        let h = wide(b.half);
        let world: [V; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let delta = sub(c, wide(b.center));
        let mut candidates = [[0.0; 3]; 15];
        for i in 0..3 {
            candidates[i] = a[i];
            candidates[3 + i] = world[i];
            for j in 0..3 {
                candidates[6 + 3 * i + j] = cross(a[i], world[j]);
            }
        }
        let mut depth = f64::INFINITY;
        for l in candidates {
            let len = norm(l);
            if len < 1e-6 {
                continue;
            }
            let l = scale(l, 1.0 / len);
            let ra: f64 = (0..3).map(|i| h[i] * dot(l, a[i]).abs()).sum();
            let rb: f64 = (0..3).map(|j| q[j] * l[j].abs()).sum();
            depth = depth.min(ra + rb - dot(l, delta).abs());
        }
        depth
    }

    /// Query box center offset and half extents, in `f64`.
    fn centered(query: Bounds) -> (V, V) {
        let offset: V =
            core::array::from_fn(|i| (f64::from(query.mins[i]) + f64::from(query.maxs[i])) * 0.5);
        let q: V = core::array::from_fn(|i| f64::from(query.maxs[i]) - offset[i]);
        (offset, q)
    }

    // ---------- fuzz case generation ----------

    struct Case {
        b: OrientedBox,
        start: Vec3,
        end: Vec3,
    }

    fn random_box(rng: &mut Rng, axes: [Vec3; 3]) -> OrientedBox {
        let mut half = [0.0; 3];
        for h in &mut half {
            *h = rng.log_range(0.01, 64.0);
        }
        if rng.chance(0.1) {
            half[(rng.next() % 3) as usize] = 0.001;
        }
        OrientedBox {
            center: narrow([
                rng.range(-64.0, 64.0),
                rng.range(-64.0, 64.0),
                rng.range(-64.0, 64.0),
            ]),
            axes,
            half: narrow(half),
        }
    }

    /// A segment aimed near the box: about half hit, some start inside, some
    /// have no length.
    fn random_segment(rng: &mut Rng, b: &OrientedBox, reach: f64) -> (Vec3, Vec3) {
        let s: V = core::array::from_fn(|i| rng.range(-1.3, 1.3) * (f64::from(b.half[i]) + reach));
        let target = world_of(b, s);
        let dir = rng.direction();
        let before = if rng.chance(0.1) {
            0.0
        } else {
            rng.range(0.0, 200.0)
        };
        let after = if rng.chance(0.05) {
            -before
        } else {
            rng.range(0.0, 100.0)
        };
        let start = sub(target, scale(dir, before));
        let end = add(target, scale(dir, after));
        let start = narrow(start);
        let end = if after == -before { start } else { narrow(end) };
        (start, end)
    }

    fn point_case(rng: &mut Rng) -> Case {
        let axes = rng.rotation();
        let b = random_box(rng, axes);
        let (start, end) = random_segment(rng, &b, 0.0);
        Case { b, start, end }
    }

    fn assert_finite(hit: &OrientedHit) {
        assert!(hit.fraction.is_finite(), "{hit:?}");
        assert!(hit.end_pos.0.iter().all(|v| v.is_finite()), "{hit:?}");
        assert!(hit.normal.0.iter().all(|v| v.is_finite()), "{hit:?}");
    }

    fn close(a: Vec3, b: V, tolerance: f64) -> bool {
        norm(sub(wide(a), b)) <= tolerance
    }

    /// Checks a kernel result against the reference expectation for a point
    /// trace of `b` from `start` to `end` (reference evaluated from
    /// `ref_start` to `ref_end`, which differ by the query offset for swept
    /// cases). Returns whether the case was compared.
    fn check_against(
        label: &str,
        b: &OrientedBox,
        expected: Expected,
        start: Vec3,
        end: Vec3,
        got: Option<OrientedHit>,
    ) -> bool {
        if expected.margin < AMBIGUOUS {
            return false;
        }
        let ctx = || format!("{label}: box {b:?} start {start:?} end {end:?} got {got:?}");
        let ref_faces = faces(b);
        let length = norm(sub(wide(end), wide(start)));
        match (expected.outcome, got) {
            (Outcome::Miss, None) => {}
            (Outcome::StartSolid, Some(hit)) => {
                assert_finite(&hit);
                assert!(hit.start_solid, "start_solid not set: {}", ctx());
                assert_eq!(hit.fraction, 0.0, "{}", ctx());
                assert_eq!(hit.end_pos, start, "{}", ctx());
                let back = if length == 0.0 {
                    [0.0; 3]
                } else {
                    scale(sub(wide(start), wide(end)), 1.0 / length)
                };
                assert!(close(hit.normal, back, 1e-5), "normal: {}", ctx());
            }
            (Outcome::Hit { fraction, face }, Some(hit)) => {
                assert_finite(&hit);
                assert!(!hit.start_solid, "start_solid set: {}", ctx());
                let off = (f64::from(hit.fraction) - fraction).abs() * expected.travel;
                assert!(
                    off <= 2e-3,
                    "fraction {} vs reference {fraction} ({off} units along the normal): {}",
                    hit.fraction,
                    ctx()
                );
                assert_eq!(hit.end_pos, start.toward(end, hit.fraction), "{}", ctx());
                if expected.tie_gap > 1e-3 {
                    assert!(
                        close(hit.normal, ref_faces[face].n, 1e-4),
                        "normal {:?} vs reference face {face} {:?}: {}",
                        hit.normal,
                        ref_faces[face].n,
                        ctx()
                    );
                }
            }
            (outcome, got) => panic!("reference {outcome:?}, kernel {got:?}: {}", ctx()),
        }
        true
    }

    // ---------- reference self-checks (no kernel) ----------

    #[test]
    fn reference_faces_match_box_coordinates() {
        let mut rng = Rng(SEED ^ 1);
        for _ in 0..200 {
            let axes = rng.rotation();
            let b = random_box(&mut rng, axes);
            let faces = faces(&b);
            for (f, face) in faces.iter().enumerate() {
                let (axis, sign) = (f / 2, if f % 2 == 0 { 1.0 } else { -1.0 });
                let n = scale(wide(b.axes[axis]), sign);
                assert!(norm(sub(face.n, n)) < 1e-5, "{b:?} face {f}");
                let mut s = [0.0; 3];
                s[axis] = sign * f64::from(b.half[axis]);
                assert!(face.dist(world_of(&b, s)).abs() < 1e-4, "{b:?} face {f}");
            }
            assert!(inside(&faces, wide(b.center)));
        }
    }

    #[test]
    fn reference_rule_agrees_with_brute_force_geometry() {
        let mut rng = Rng(SEED ^ 2);
        let (mut hits, mut misses, mut solid) = (0, 0, 0);
        for _ in 0..3000 {
            let Case { b, start, end } = point_case(&mut rng);
            let (start, end) = (wide(start), wide(end));
            let expected = expected_point_trace(&b, start, end);
            if expected.margin < AMBIGUOUS {
                continue;
            }
            let faces = faces(&b);
            let samples = 4096;
            let spacing = norm(sub(end, start)) / samples as f64;
            let deepest = brute_deepest(&faces, start, end, samples);
            let contact = brute_first_contact(&faces, start, end, samples);
            match expected.outcome {
                Outcome::StartSolid => {
                    solid += 1;
                    assert!(inside(&faces, start));
                }
                Outcome::Hit { fraction, face } => {
                    hits += 1;
                    // Never reported unless the segment comes within the
                    // early-stop band of the box.
                    assert!(
                        deepest >= -(EPS + spacing + 1e-6),
                        "{b:?} {start:?} {end:?}"
                    );
                    // Stops outside the box, in front of the face it enters,
                    // and never after the true first contact.
                    let stop = lerp(start, end, fraction);
                    if fraction > 0.0 {
                        assert!(!inside(&faces, stop), "{b:?} {start:?} {end:?}");
                        assert!((faces[face].dist(stop) - EPS).abs() < 1e-6);
                    }
                    if let Some(t) = contact {
                        assert!(fraction <= t + 1e-9, "{fraction} after contact {t}");
                    }
                }
                Outcome::Miss => {
                    misses += 1;
                    // A segment that goes deeper than the band always hits.
                    assert!(deepest < EPS + 1e-6, "missed depth {deepest}: {b:?}");
                }
            }
        }
        assert!(
            hits > 300 && misses > 300 && solid > 30,
            "{hits} {misses} {solid}"
        );
    }

    // ---------- fuzz: kernel against reference ----------

    #[test]
    fn fuzz_point_traces_match_reference() {
        let mut rng = Rng(SEED ^ 3);
        let mut compared = 0;
        let mut hits = 0;
        for n in 0..20_000 {
            let Case { b, start, end } = point_case(&mut rng);
            let expected = expected_point_trace(&b, wide(start), wide(end));
            let got = b.trace(start, end, point());
            if check_against(&format!("case {n}"), &b, expected, start, end, got) {
                compared += 1;
                hits += matches!(expected.outcome, Outcome::Hit { .. }) as usize;
            }
        }
        assert!(compared > 15_000 && hits > 3_000, "{compared} {hits}");
    }

    #[test]
    fn fuzz_swept_boxes_exact_unrotated() {
        let mut rng = Rng(SEED ^ 4);
        let mut compared = 0;
        for n in 0..10_000 {
            let axes = rng.signed_permutation();
            let b = random_box(&mut rng, axes);
            let query = Bounds {
                mins: narrow(core::array::from_fn(|_| -rng.log_range(0.01, 32.0))),
                maxs: narrow(core::array::from_fn(|_| rng.log_range(0.01, 32.0))),
            };
            let (offset, q) = centered(query);
            let (start, end) = random_segment(&mut rng, &b, 16.0);
            // The set of query positions touching the box is the world box
            // around its corners grown by q: an unrotated box of its own.
            let corners: [V; 8] = core::array::from_fn(|k| corner(&b, k));
            let reach: V = core::array::from_fn(|j| {
                corners
                    .iter()
                    .map(|c| c[j])
                    .fold(f64::NEG_INFINITY, f64::max)
                    - f64::from(b.center[j])
            });
            let minkowski = OrientedBox {
                center: b.center,
                axes: IDENTITY,
                half: narrow(add(reach, q)),
            };
            let expected =
                expected_point_trace(&minkowski, add(wide(start), offset), add(wide(end), offset));
            let got = b.trace(start, end, query);
            // Normals are compared only where no other face ties for the
            // enter fraction, so face order (box axes here, world axes in the
            // reference) does not matter.
            let label = format!("case {n}, box {b:?}, query {query:?}");
            if check_against(&label, &minkowski, expected, start, end, got) {
                compared += 1;
            }
        }
        assert!(compared > 7_000, "{compared}");
    }

    #[test]
    fn fuzz_swept_boxes_never_miss_rotated() {
        let mut rng = Rng(SEED ^ 5);
        let mut deep = 0;
        for n in 0..2_000 {
            let axes = rng.rotation();
            let b = random_box(&mut rng, axes);
            let qs: V = core::array::from_fn(|_| rng.log_range(0.5, 32.0));
            let shift: V = core::array::from_fn(|_| rng.range(-4.0, 4.0));
            let query = Bounds {
                mins: narrow(sub(shift, qs)),
                maxs: narrow(add(shift, qs)),
            };
            let (offset, q) = centered(query);
            let (start, end) = random_segment(&mut rng, &b, norm(qs));
            let (s, e) = (add(wide(start), offset), add(wide(end), offset));
            let samples = 1024;
            let first_deep = (0..=samples)
                .map(|k| k as f64 / samples as f64)
                .find(|&t| sat_depth(&b, lerp(s, e, t), q) >= EPS + 0.02);
            let got = b.trace(start, end, query);
            if let Some(hit) = &got {
                assert_finite(hit);
                assert_eq!(hit.end_pos, start.toward(end, hit.fraction));
            }
            if let Some(t) = first_deep {
                deep += 1;
                let hit = got.unwrap_or_else(|| {
                    panic!("case {n}: missed a contact at {t}: {b:?} {start:?} {end:?} {query:?}")
                });
                assert!(
                    f64::from(hit.fraction) <= t + 1e-4,
                    "case {n}: hit at {} after contact at {t}: {b:?} {start:?} {end:?} {query:?}",
                    hit.fraction
                );
            }
        }
        assert!(deep > 500, "{deep}");
    }

    // ---------- named cases ----------

    fn unit_box() -> OrientedBox {
        OrientedBox {
            center: Vec3::ZERO,
            axes: IDENTITY,
            half: Vec3([10.0; 3]),
        }
    }

    fn general_box() -> OrientedBox {
        OrientedBox {
            center: Vec3([12.0, -7.0, 30.0]),
            axes: axes_from_quat({
                let q: [f64; 4] = [0.3, -0.5, 0.2, 0.7848];
                let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
                [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
            }),
            half: Vec3([14.0, 6.0, 3.0]),
        }
    }

    /// Seeded fault "missing early stop" turns this red.
    #[test]
    fn point_hit_stops_short_of_face() {
        let b = unit_box();
        let (start, end) = (Vec3([100.0, 0.0, 0.0]), Vec3([0.0, 0.0, 0.0]));
        let hit = b.trace(start, end, point()).expect("head-on hit");
        assert_eq!(hit.fraction, ((90.0 - EPS) / 100.0) as f32);
        assert_eq!(hit.end_pos, start.toward(end, hit.fraction));
        assert!((hit.end_pos[0] - 10.125).abs() < 1e-4, "{hit:?}");
        assert_eq!(hit.normal, Vec3([1.0, 0.0, 0.0]));
        assert!(!hit.start_solid);

        // Rotated: the stop is 0.125 in front of the face along its normal,
        // even for an oblique trace.
        let b = general_box();
        let start = narrow(world_of(&b, [54.0, 2.0, -1.0]));
        let end = narrow(world_of(&b, [-6.0, -1.0, 1.5]));
        let hit = b.trace(start, end, point()).expect("oblique hit");
        let face = faces(&b)[0];
        assert!(close(hit.normal, face.n, 1e-5), "{hit:?}");
        let gap = face.dist(wide(hit.end_pos));
        assert!(
            (gap - EPS).abs() < 1e-3,
            "stopped {gap} in front of the face"
        );
    }

    /// Seeded fault "inverse rotation used" turns this red: under the inverse
    /// of a 30 degree yaw, the target point lands outside the thin side of
    /// the box.
    #[test]
    fn rotated_point_trace_uses_world_to_box_rotation() {
        let b = OrientedBox {
            center: Vec3::ZERO,
            axes: yaw(30.0),
            half: Vec3([50.0, 1.0, 1.0]),
        };
        let target = world_of(&b, [40.0, 0.0, 0.0]);
        let start = narrow(add(target, [0.0, 0.0, 50.0]));
        let end = narrow(sub(target, [0.0, 0.0, 50.0]));
        let hit = b
            .trace(start, end, point())
            .expect("hit along the rotated arm");
        assert!((f64::from(hit.fraction) - (49.0 - EPS) / 100.0).abs() < 1e-5);
        assert!(close(hit.normal, [0.0, 0.0, 1.0], 1e-6), "{hit:?}");

        // And a point the inverse rotation would put inside misses.
        let wrong = [
            40.0 * 30f64.to_radians().cos(),
            -40.0 * 30f64.to_radians().sin(),
            0.0,
        ];
        let start = narrow(add(wrong, [0.0, 0.0, 50.0]));
        let end = narrow(sub(wrong, [0.0, 0.0, 50.0]));
        assert_eq!(b.trace(start, end, point()), None);
    }

    #[test]
    fn point_trace_parallel_to_face() {
        let b = unit_box();
        let expected = ((40.0 - EPS) / 100.0) as f32;
        // Inside the slab of the z faces.
        let hit = b
            .trace(Vec3([50.0, 0.0, 5.0]), Vec3([-50.0, 0.0, 5.0]), point())
            .expect("hit");
        assert_eq!(
            (hit.fraction, hit.normal),
            (expected, Vec3([1.0, 0.0, 0.0]))
        );
        // In the plane of the +z face: that face does not limit the trace.
        let hit = b
            .trace(Vec3([50.0, 0.0, 10.0]), Vec3([-50.0, 0.0, 10.0]), point())
            .expect("hit in face plane");
        assert_eq!(
            (hit.fraction, hit.normal),
            (expected, Vec3([1.0, 0.0, 0.0]))
        );
        // Parallel, 0.05 outside the +z face: inside the early-stop band, a miss.
        assert_eq!(
            b.trace(Vec3([50.0, 0.0, 10.05]), Vec3([-50.0, 0.0, 10.05]), point()),
            None
        );
        // Rotated box, parallel inside the slab.
        let b = general_box();
        let start = narrow(world_of(&b, [60.0, 1.0, 2.0]));
        let end = narrow(world_of(&b, [-60.0, 1.0, 2.0]));
        let hit = b.trace(start, end, point()).expect("rotated parallel hit");
        assert_finite(&hit);
        assert!(close(hit.normal, faces(&b)[0].n, 1e-5), "{hit:?}");
        assert!((f64::from(hit.fraction) - (46.0 - EPS) / 120.0).abs() < 1e-4);
    }

    #[test]
    fn point_trace_along_edge() {
        let b = unit_box();
        // On the line of the +y/+z edge: enters through the +x face.
        let hit = b
            .trace(Vec3([50.0, 10.0, 10.0]), Vec3([-50.0, 10.0, 10.0]), point())
            .expect("edge hit");
        assert_eq!(hit.fraction, ((40.0 - EPS) / 100.0) as f32);
        assert_eq!(hit.normal, Vec3([1.0, 0.0, 0.0]));
        // Parallel to that edge, just outside both faces: a miss.
        assert_eq!(
            b.trace(
                Vec3([50.0, 10.05, 10.05]),
                Vec3([-50.0, 10.05, 10.05]),
                point()
            ),
            None
        );
    }

    #[test]
    fn point_trace_through_corner() {
        let b = unit_box();
        // Equal enter fractions on +x, +y, +z: the first face in order wins.
        let hit = b
            .trace(Vec3([30.0; 3]), Vec3([0.0; 3]), point())
            .expect("corner hit");
        assert_eq!(hit.fraction, ((20.0 - EPS) / 30.0) as f32);
        assert_eq!(hit.normal, Vec3([1.0, 0.0, 0.0]));
        // Grazing past the corner, outside two faces all the way: a miss.
        assert_eq!(
            b.trace(
                Vec3([10.05, 10.05, 50.0]),
                Vec3([10.05, 10.05, -50.0]),
                point()
            ),
            None
        );
        // Rotated box: into the (+,+,+) corner from outside.
        let b = general_box();
        let start = narrow(world_of(&b, [34.0, 26.0, 23.0]));
        let end = narrow(wide(b.center));
        let hit = b.trace(start, end, point()).expect("rotated corner hit");
        assert_finite(&hit);
        let expected = expected_point_trace(&b, wide(start), wide(end));
        let Outcome::Hit { fraction, .. } = expected.outcome else {
            panic!("reference {expected:?}");
        };
        assert!((f64::from(hit.fraction) - fraction).abs() < 1e-4, "{hit:?}");
        // d1 is 20 on +x, +y, +z; +z has the shortest travel, so it enters last.
        assert!(close(hit.normal, wide(b.axes[2]), 1e-5), "{hit:?}");
    }

    #[test]
    fn start_inside_is_solid_at_zero_with_back_normal() {
        let b = unit_box();
        let start = Vec3([1.0, 2.0, 3.0]);
        let hit = b
            .trace(start, Vec3([51.0, 2.0, 3.0]), point())
            .expect("inside");
        assert!(hit.start_solid && hit.fraction == 0.0 && hit.end_pos == start);
        assert!(close(hit.normal, [-1.0, 0.0, 0.0], 1e-6), "{hit:?}");
        // On the surface counts as inside.
        let on = Vec3([10.0, 0.0, 0.0]);
        let hit = b
            .trace(on, Vec3([20.0, 0.0, 0.0]), point())
            .expect("on face");
        assert!(hit.start_solid && hit.fraction == 0.0);
        // Rotated: the normal is back along the trace, unit length.
        let b = general_box();
        let start = narrow(world_of(&b, [3.0, -2.0, 1.0]));
        let end = narrow(world_of(&b, [80.0, 40.0, -20.0]));
        let hit = b.trace(start, end, point()).expect("rotated inside");
        let back = sub(wide(start), wide(end));
        assert!(hit.start_solid && hit.fraction == 0.0 && hit.end_pos == start);
        assert!(close(hit.normal, scale(back, 1.0 / norm(back)), 1e-6));
        // Swept: the query box already overlaps.
        let hit = unit_box()
            .trace(Vec3([12.0, 0.0, 0.0]), Vec3([40.0, 0.0, 0.0]), cube(4.0))
            .expect("swept inside");
        assert!(hit.start_solid && hit.fraction == 0.0);
    }

    #[test]
    fn zero_length_traces() {
        let b = unit_box();
        // Inside: a hit with a zero normal.
        let p = Vec3([1.0, 2.0, 3.0]);
        assert_eq!(
            b.trace(p, p, point()),
            Some(OrientedHit {
                fraction: 0.0,
                end_pos: p,
                normal: Vec3::ZERO,
                start_solid: true,
            })
        );
        // Outside, far and within the early-stop band: no hit.
        for p in [Vec3([50.0, 0.0, 0.0]), Vec3([10.05, 0.0, 0.0])] {
            assert_eq!(b.trace(p, p, point()), None, "{p:?}");
        }
        // Swept, outside.
        let p = Vec3([20.0, 0.0, 0.0]);
        assert_eq!(b.trace(p, p, cube(4.0)), None);
    }

    #[test]
    fn thin_box_is_hit_head_on_and_edge_on() {
        let b = OrientedBox {
            center: Vec3::ZERO,
            axes: IDENTITY,
            half: Vec3([0.001, 10.0, 10.0]),
        };
        let hit = b
            .trace(Vec3([5.0, 0.0, 0.0]), Vec3([-5.0, 0.0, 0.0]), point())
            .expect("through the thin side");
        assert_finite(&hit);
        assert!((f64::from(hit.fraction) - (4.999 - EPS) / 10.0).abs() < 1e-5);
        assert_eq!(hit.normal, Vec3([1.0, 0.0, 0.0]));
        let hit = b
            .trace(Vec3([0.0, 50.0, 0.0]), Vec3([0.0, -50.0, 0.0]), point())
            .expect("edge-on");
        assert_finite(&hit);
        assert_eq!(hit.normal, Vec3([0.0, 1.0, 0.0]));
        // Rotated and thin, oblique: compare with the reference.
        let b = OrientedBox {
            half: Vec3([20.0, 0.01, 8.0]),
            ..general_box()
        };
        let start = narrow(world_of(&b, [3.0, 40.0, 2.0]));
        let end = narrow(world_of(&b, [-4.0, -40.0, -1.0]));
        let expected = expected_point_trace(&b, wide(start), wide(end));
        assert!(matches!(expected.outcome, Outcome::Hit { .. }));
        let got = b.trace(start, end, point());
        assert!(check_against("thin", &b, expected, start, end, got));
    }

    /// Seeded fault "swept extents not grown" turns this red.
    #[test]
    fn swept_box_unrotated_matches_minkowski_box() {
        let b = unit_box();
        // Asymmetric query box: offset (-1, 0, 0), half extents (3, 1, 1).
        let query = Bounds {
            mins: Vec3([-4.0, -1.0, -1.0]),
            maxs: Vec3([2.0, 1.0, 1.0]),
        };
        let (start, end) = (Vec3([100.0, 0.0, 0.0]), Vec3([0.0, 0.0, 0.0]));
        let hit = b.trace(start, end, query).expect("swept hit");
        assert_eq!(hit.fraction, ((86.0 - EPS) / 100.0) as f32);
        assert_eq!(hit.end_pos, start.toward(end, hit.fraction));
        // The query box's -x side stops 0.125 in front of the +x face.
        assert!((hit.end_pos[0] + query.mins[0] - 10.125).abs() < 1e-4);
        assert_eq!(hit.normal, Vec3([1.0, 0.0, 0.0]));
        // Beyond the grown reach (11.5 + 0.125): a miss.
        assert_eq!(
            b.trace(
                Vec3([100.0, 12.0, 0.0]),
                Vec3([-100.0, 12.0, 0.0]),
                cube(1.5)
            ),
            None
        );
        // Within the grown reach, outside the box itself: a hit only when
        // the extents grow.
        assert!(
            b.trace(
                Vec3([100.0, 10.5, 0.0]),
                Vec3([-100.0, 10.5, 0.0]),
                cube(1.5)
            )
            .is_some()
        );
    }

    /// Seeded fault "swept extents not grown" turns this red: the corner of a
    /// box yawed 45 degrees reaches x = 14.142, so a cube of half size 4
    /// sliding along -x touches it at x = 18.142.
    #[test]
    fn swept_box_rotated_never_misses_corner_contact() {
        let b = OrientedBox {
            axes: yaw(45.0),
            ..unit_box()
        };
        let (start, end) = (Vec3([100.0, 0.0, 0.0]), Vec3([0.0, 0.0, 0.0]));
        let hit = b.trace(start, end, cube(4.0)).expect("corner contact");
        let contact = 4.0 + 10.0 * 2f64.sqrt();
        assert!(
            f64::from(hit.end_pos[0]) >= contact,
            "went past the contact: {hit:?}"
        );
        // A real contact off the diagonal, by the separating-axis reference.
        let (start, end) = (Vec3([60.0, 5.0, 9.0]), Vec3([-60.0, 5.0, 9.0]));
        assert!(sat_depth(&b, [16.0, 5.0, 9.0], [4.0; 3]) > EPS);
        let hit = b
            .trace(start, end, cube(4.0))
            .expect("off-diagonal contact");
        assert!(f64::from(hit.end_pos[0]) >= 16.0, "{hit:?}");
    }

    #[test]
    fn bounds_are_exact_reach() {
        let b = unit_box();
        assert_eq!(b.bounds(), cube(10.0));
        let mut rng = Rng(SEED ^ 6);
        for b in [general_box()].into_iter().chain((0..200).map(|_| {
            let axes = rng.rotation();
            random_box(&mut rng, axes)
        })) {
            let corners: [V; 8] = core::array::from_fn(|k| corner(&b, k));
            let bounds = b.bounds();
            for j in 0..3 {
                let lo = corners.iter().map(|c| c[j]).fold(f64::INFINITY, f64::min);
                let hi = corners
                    .iter()
                    .map(|c| c[j])
                    .fold(f64::NEG_INFINITY, f64::max);
                let tolerance = 1e-4 * (1.0 + f64::from(b.center[j]).abs());
                assert!((f64::from(bounds.mins[j]) - lo).abs() < tolerance, "{b:?}");
                assert!((f64::from(bounds.maxs[j]) - hi).abs() < tolerance, "{b:?}");
            }
        }
    }
}
