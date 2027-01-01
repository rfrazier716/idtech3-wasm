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
        let _ = (
            shader,
            created_ms,
            lifetime_ms,
            fade_ms,
            alpha_fade,
            color,
            points,
            ZERO_VERTEX,
        );
        todo!("fill: copy up to MARK_MAX_VERTS")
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
    /// A pool of at most `capacity` marks, storage reserved now.
    pub fn with_capacity(capacity: usize) -> Self {
        let _ = capacity;
        todo!("fill: reserve")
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
        let _ = mark;
        todo!("fill: group eviction from the front, push back")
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
        let _ = (now_ms, scene);
        todo!("fill: transcribe CG_AddMarks with per-mark times")
    }
}

/// Stock `colors[i] = c * 255` bytes for a 0..=1 color (C
/// float-to-byte; saturating here).
pub fn color_bytes(color: [f32; 4]) -> [u8; 4] {
    let _ = color;
    todo!("fill: (c * 255.0) as u8 per channel")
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

impl ImpactFrame {
    /// The frame at `origin` facing `dir` with the texture rotated
    /// `orientation_deg` about it. `None` when `radius <= 0` (stock
    /// `CG_Error`) or `dir` is zero.
    pub fn new(origin: Vec3, dir: Vec3, orientation_deg: f32, radius: f32) -> Option<Self> {
        let _ = (origin, dir, orientation_deg, radius);
        todo!("fill: VectorNormalize2, PerpendicularVector, RotatePointAroundVector, CrossProduct")
    }

    /// The square to clip, in stock order: `-a1-a2`, `+a1-a2`,
    /// `+a1+a2`, `-a1+a2` (each times `radius`, about `origin`).
    pub fn corners(&self) -> [Vec3; 4] {
        todo!("fill: stock originalPoints")
    }

    /// The clip projection, `dir * -depth` (stock depth 20).
    pub fn projection(&self, depth: f32) -> Vec3 {
        let _ = depth;
        todo!("fill: VectorScale(dir, -depth)")
    }

    /// A clipped point textured in this frame with color `rgba`.
    pub fn vertex(&self, xyz: Vec3, rgba: [u8; 4]) -> SceneVertex {
        let _ = (xyz, rgba);
        todo!("fill: st = 0.5 + delta . axis * (0.5 * 1.0 / radius)")
    }
}
