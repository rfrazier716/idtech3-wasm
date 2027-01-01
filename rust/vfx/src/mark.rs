//! Wall decals: a lifetime pool over polygons the caller clipped.
//!
//! C is the spec: `CG_InitMarkPolys`, `CG_AllocMark`, `CG_FreeMarkPoly`,
//! `CG_ImpactMark` and `CG_AddMarks` (`engine/code/cgame/cg_marks.c`).
//!
//! Stock `CG_ImpactMark` builds a texture frame around the impact
//! (`axis[0]` the normalized direction, `axis[1]` from
//! `PerpendicularVector`, `axis[2]` that rotated by the orientation
//! about `axis[0]`, then `axis[1] = axis[0] x axis[2]`), a square of
//! half size `radius` in it, asks `CM_MarkFragments` to clip it onto the
//! world along `dir * -20`, textures every clipped point with
//! `st = 0.5 + (p - origin) . axis[1|2] * (0.5 / radius)`, and stores
//! each fragment (truncated to 10 points) as one mark stamped with the
//! frame time. `CG_AddMarks` walks newest to oldest, frees marks older
//! than 10 s, fades the last second in integer arithmetic
//! (`fade = 255 * t / 1000`, into alpha or into `color * fade`), and
//! submits each.
//!
//! Not carried over: the intrusive lists, the static array, `markTotal`,
//! the `CM_MarkFragments` call (the engine's or the game's; this crate
//! owns no world geometry), the hard-coded 10 s / 1 s times, the
//! energy-mark shader special case, and `cg_addMarks`. Lifetime and
//! fade are per mark; a game with a per-shader rule (the stock energy
//! burst) applies it through [`MarkPool::iter_mut`] before submitting.
//!
//! Kept: capacity never grows; a full pool evicts the oldest mark and
//! every mark stamped with the same time (one impact's fragments leave
//! together, as stock's `while (... time == prevMark->time)` loop);
//! more than [`MARK_MAX_VERTS`] points truncate; removal when
//! `now - created > lifetime` (strictly after); the integer fade and
//! its byte conversions; submission newest first. Fading is computed
//! into scratch at submit from the stored color, which gives the same
//! bytes as stock's in-place writes.
//!
//! Ownership: the pool copies each polygon's vertices in; nothing is
//! borrowed from the caller's clipping buffers.

use alloc::collections::VecDeque;

use contracts::{Scene, SceneVertex, ShaderHandle, Vec3};

/// Most points one stored mark keeps (stock `MAX_VERTS_ON_POLY`).
pub const MARK_MAX_VERTS: usize = 10;

const ZERO_VERTEX: SceneVertex = SceneVertex {
    xyz: [0.0; 3],
    st: [0.0; 2],
    modulate: [0; 4],
};

/// One stored decal polygon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkPoly {
    pub shader: ShaderHandle,
    /// Frame time the impact happened; marks from one impact share it.
    pub created_ms: i32,
    /// Removed once `now - created_ms > lifetime_ms` (stock 10000).
    pub lifetime_ms: i32,
    /// Length of the fade before removal (stock 1000); `<= 0` never
    /// fades.
    pub fade_ms: i32,
    /// Fade alpha (true) or color (false).
    pub alpha_fade: bool,
    /// The color the fade scales (stock `mark->color`, 0..=1).
    pub color: [f32; 4],
    verts: [SceneVertex; MARK_MAX_VERTS],
    num_verts: u8,
}

impl MarkPoly {
    /// A mark from clipped, textured `points`; only the first
    /// [`MARK_MAX_VERTS`] are kept (stock truncation).
    pub fn new(
        shader: ShaderHandle,
        created_ms: i32,
        lifetime_ms: i32,
        fade_ms: i32,
        alpha_fade: bool,
        color: [f32; 4],
        points: &[SceneVertex],
    ) -> Self {
        let mut verts = [ZERO_VERTEX; MARK_MAX_VERTS];
        let num_verts = points.len().min(MARK_MAX_VERTS);
        verts[..num_verts].copy_from_slice(&points[..num_verts]);
        Self {
            shader,
            created_ms,
            lifetime_ms,
            fade_ms,
            alpha_fade,
            color,
            verts,
            num_verts: num_verts as u8,
        }
    }

    pub fn verts(&self) -> &[SceneVertex] {
        &self.verts[..self.num_verts as usize]
    }

    /// Mutable vertices, for a game rule that rewrites stored colors.
    pub fn verts_mut(&mut self) -> &mut [SceneVertex] {
        &mut self.verts[..self.num_verts as usize]
    }
}

/// A fixed-capacity decal pool. Game-owned; sized at session begin.
#[derive(Clone, Debug)]
pub struct MarkPool {
    /// Oldest at the front.
    marks: VecDeque<MarkPoly>,
    capacity: usize,
}

impl MarkPool {
    /// A pool of at most `capacity` marks, storage reserved now when
    /// reservable; an unreservable capacity grows on demand instead
    /// of panicking, as in [`crate::EffectPool`].
    pub fn with_capacity(capacity: usize) -> Self {
        let mut marks = VecDeque::new();
        let _ = marks.try_reserve_exact(capacity);
        Self { marks, capacity }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    pub fn clear(&mut self) {
        self.marks.clear();
    }

    /// Stores `mark` as the newest. When full, first evicts the oldest
    /// mark and every following mark with the same `created_ms`
    /// (stock). Answers how many were evicted. Zero capacity stores
    /// nothing and answers 0.
    pub fn add(&mut self, mark: MarkPoly) -> usize {
        if self.capacity == 0 {
            return 0;
        }
        let mut evicted = 0usize;
        if self.marks.len() >= self.capacity {
            // Stock CG_AllocMark: free the oldest and every following
            // mark stamped with the same time.
            let oldest_time = self.marks.front().map(|m| m.created_ms);
            while self.marks.front().map(|m| m.created_ms) == oldest_time {
                self.marks.pop_front();
                evicted += 1;
            }
        }
        self.marks.push_back(mark);
        evicted
    }

    /// Oldest to newest.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &MarkPoly> + DoubleEndedIterator {
        self.marks.iter()
    }

    /// Oldest to newest.
    pub fn iter_mut(
        &mut self,
    ) -> impl ExactSizeIterator<Item = &mut MarkPoly> + DoubleEndedIterator {
        self.marks.iter_mut()
    }

    /// Removes expired marks, then submits every live mark newest first
    /// with its end-of-life fade applied (module docs). Answers the
    /// number of polygons submitted. No allocation.
    pub fn submit(&mut self, now_ms: i32, scene: &mut dyn Scene) -> usize {
        // Stock CG_AddMarks: remove when now > created + lifetime,
        // strictly after, in wrapping arithmetic.
        self.marks
            .retain(|mark| now_ms.wrapping_sub(mark.created_ms) <= mark.lifetime_ms);
        let mut submitted = 0usize;
        for mark in self.marks.iter().rev() {
            // Remaining life; stock t = created + TOTAL - now.
            let remaining = mark
                .lifetime_ms
                .wrapping_sub(now_ms.wrapping_sub(mark.created_ms));
            let mut verts = mark.verts;
            if mark.fade_ms > 0 && remaining < mark.fade_ms {
                // Stock integer fade: 255 * t / FADE_TIME. Here t is
                // in 0..fade_ms for a live mark, so no overflow beyond
                // what stock's int arithmetic would do at huge fades;
                // widening keeps hostile fade_ms from panicking.
                let fade = (255i64 * remaining as i64 / mark.fade_ms as i64) as i32;
                if mark.alpha_fade {
                    for vert in &mut verts[..mark.num_verts as usize] {
                        vert.modulate[3] = fade as u8;
                    }
                } else {
                    for vert in &mut verts[..mark.num_verts as usize] {
                        vert.modulate[0] = (mark.color[0] * fade as f32) as u8;
                        vert.modulate[1] = (mark.color[1] * fade as f32) as u8;
                        vert.modulate[2] = (mark.color[2] * fade as f32) as u8;
                    }
                }
            }
            scene.add_poly(mark.shader, &verts[..mark.num_verts as usize]);
            submitted += 1;
        }
        submitted
    }
}

/// Stock `colors[i] = c * 255` bytes for a 0..=1 color (C
/// float-to-byte; saturating here).
pub fn color_bytes(color: [f32; 4]) -> [u8; 4] {
    [
        (color[0] * 255.0) as u8,
        (color[1] * 255.0) as u8,
        (color[2] * 255.0) as u8,
        (color[3] * 255.0) as u8,
    ]
}

/// The texture frame around one impact (stock `CG_ImpactMark` before
/// and after its `CM_MarkFragments` call).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactFrame {
    pub origin: Vec3,
    /// The impact direction as given (the projection uses it
    /// unnormalized, as stock).
    pub dir: Vec3,
    /// `axis[0]` normal, `axis[1]`/`axis[2]` the texture axes.
    pub axis: [Vec3; 3],
    pub radius: f32,
}

/// Stock `PerpendicularVector` (q_math.c): project the least-aligned
/// axis onto the plane of the unit `src`, then normalize.
fn perpendicular(src: Vec3) -> Vec3 {
    let mut pos = 0usize;
    let mut minelem = 1.0f32;
    for (i, lane) in src.iter().enumerate() {
        if lane.abs() < minelem {
            pos = i;
            minelem = lane.abs();
        }
    }
    let mut temp = [0.0f32; 3];
    temp[pos] = 1.0;
    // ProjectPointOnPlane.
    let inv_denom = 1.0 / deterministic_math::dot(src, src);
    let d = deterministic_math::dot(src, temp) * inv_denom;
    let n = deterministic_math::scale(src, inv_denom);
    let projected = [temp[0] - d * n[0], temp[1] - d * n[1], temp[2] - d * n[2]];
    deterministic_math::normalize(projected).0
}

/// Stock `RotatePointAroundVector` (q_math.c), matrix form, with
/// deterministic sine and cosine.
fn rotate_around(dir: Vec3, point: Vec3, degrees: f32) -> Vec3 {
    let vf = dir;
    let vr = perpendicular(dir);
    let vup = deterministic_math::cross(vr, vf);
    // m columns are vr, vup, vf; im is its transpose.
    let m = [
        [vr[0], vup[0], vf[0]],
        [vr[1], vup[1], vf[1]],
        [vr[2], vup[2], vf[2]],
    ];
    let im = [
        [m[0][0], m[1][0], m[2][0]],
        [m[0][1], m[1][1], m[2][1]],
        [m[0][2], m[1][2], m[2][2]],
    ];
    let rad = degrees * core::f32::consts::PI / 180.0;
    let (s, c) = deterministic_math::sin_cos(rad);
    let zrot = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
    let multiply = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| {
        let mut out = [[0.0f32; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        out
    };
    let rot = multiply(multiply(m, zrot), im);
    [
        rot[0][0] * point[0] + rot[0][1] * point[1] + rot[0][2] * point[2],
        rot[1][0] * point[0] + rot[1][1] * point[1] + rot[1][2] * point[2],
        rot[2][0] * point[0] + rot[2][1] * point[1] + rot[2][2] * point[2],
    ]
}

impl ImpactFrame {
    /// The frame at `origin` facing `dir` with the texture rotated
    /// `orientation_deg` about it. `None` when `radius <= 0` (stock
    /// `CG_Error`) or `dir` is zero.
    pub fn new(origin: Vec3, dir: Vec3, orientation_deg: f32, radius: f32) -> Option<Self> {
        if radius.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let (axis0, length) = deterministic_math::normalize(dir);
        if length == 0.0 || !length.is_finite() {
            return None;
        }
        let perp = perpendicular(axis0);
        let axis2 = rotate_around(axis0, perp, orientation_deg);
        let axis1 = deterministic_math::cross(axis0, axis2);
        Some(Self {
            origin,
            dir,
            axis: [axis0, axis1, axis2],
            radius,
        })
    }

    /// The square to clip, in stock order: `-a1-a2`, `+a1-a2`,
    /// `+a1+a2`, `-a1+a2` (each times `radius`, about `origin`).
    pub fn corners(&self) -> [Vec3; 4] {
        let (o, a1, a2, r) = (self.origin, self.axis[1], self.axis[2], self.radius);
        let corner = |s1: f32, s2: f32| {
            [
                o[0] + s1 * r * a1[0] + s2 * r * a2[0],
                o[1] + s1 * r * a1[1] + s2 * r * a2[1],
                o[2] + s1 * r * a1[2] + s2 * r * a2[2],
            ]
        };
        // Stock originalPoints order; sign multiplies are exact, but
        // s * r * a associates as (s * r) * a, matching origin -+-
        // radius * axis in stock up to the exact sign.
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ]
    }

    /// The clip projection, `dir * -depth` (stock depth 20).
    pub fn projection(&self, depth: f32) -> Vec3 {
        deterministic_math::scale(self.dir, -depth)
    }

    /// A clipped point textured in this frame with color `rgba`.
    pub fn vertex(&self, xyz: Vec3, rgba: [u8; 4]) -> SceneVertex {
        let delta = deterministic_math::sub(xyz, self.origin);
        let tex_coord_scale = 0.5 * 1.0 / self.radius;
        SceneVertex {
            xyz,
            st: [
                0.5 + deterministic_math::dot(delta, self.axis[1]) * tex_coord_scale,
                0.5 + deterministic_math::dot(delta, self.axis[2]) * tex_coord_scale,
            ],
            modulate: rgba,
        }
    }
}
