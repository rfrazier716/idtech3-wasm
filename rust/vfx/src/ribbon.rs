//! View-aligned ribbons (beams and trails).
//!
//! C is the spec for one segment: `RB_SurfaceRailCore` and `DoRailCore`
//! (`engine/code/renderergl1/tr_surface.c`): the side vector is the
//! normalized cross product of the view-to-start and view-to-end
//! directions, the strip spans `+-width` along it, `t` is 0 on the
//! `+side` edge and 1 on the `-side` edge, and `s` runs along the
//! length.
//!
//! Generalized to many points, which stock never does in engine code
//! (ioquake3 draws each rail as one segment; Tremulous and Enemy
//! Territory keep their own trail systems, used here as precedent
//! only): each point gets its own side vector,
//! `normalize(cross(point - view_origin, tangent))` with the tangent
//! the central difference of its neighbours (one-sided at the ends), so
//! consecutive quads share an edge and there are no cracks. A point
//! whose side is degenerate (view on the line, or coincident
//! neighbours) takes the nearest earlier valid side, else the nearest
//! later one; if no point has a valid side nothing is emitted. Each
//! segment is one quad in fan order `a+`, `a-`, `b-`, `b+`, with `s`
//! the caller's per-point `u` (scrolling is the caller moving `u`) and
//! per-point color.
//!
//! Not carried over: `r_railCoreWidth`, the quarter-bright first
//! vertex, `RT_RAIL_CORE`/`RT_LIGHTNING` refEntity types, and the rail
//! spiral; those are game content.

use alloc::collections::VecDeque;

use contracts::{Scene, ShaderHandle, Vec3};

/// One point on a ribbon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonPoint {
    pub origin: Vec3,
    /// Half the strip width here.
    pub half_width: f32,
    pub rgba: [u8; 4],
    /// Texture `s` here.
    pub u: f32,
}

/// Quads [`emit_ribbon`] submits for `points` points with a valid side:
/// one per segment, none under two points.
pub fn ribbon_quad_count(points: usize) -> usize {
    points.saturating_sub(1)
}

/// Submits one quad per segment of `points` as seen from
/// `view_origin` (module docs). Answers the number of polygons
/// submitted. No allocation.
pub fn emit_ribbon(
    scene: &mut dyn Scene,
    shader: ShaderHandle,
    points: &[RibbonPoint],
    view_origin: Vec3,
) -> usize {
    let _ = (scene, shader, points, view_origin);
    todo!("fill: per-point sides, shared edges, fan order a+ a- b- b+")
}

/// A bounded history of ribbon points with the time each was laid,
/// oldest first. Pushing into a full trail drops the oldest point.
/// Game-owned; usually one per trailing effect inside the game's
/// effect type, or in a side pool.
#[derive(Clone, Debug)]
pub struct RibbonTrail {
    points: VecDeque<RibbonPoint>,
    times: VecDeque<i32>,
    capacity: usize,
}

impl RibbonTrail {
    pub fn with_capacity(capacity: usize) -> Self {
        let _ = capacity;
        todo!("fill: reserve both rings")
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn clear(&mut self) {
        self.points.clear();
        self.times.clear();
    }

    /// Lays `point` at `time_ms` as the newest, dropping the oldest when
    /// full. Zero capacity keeps nothing.
    pub fn push(&mut self, time_ms: i32, point: RibbonPoint) {
        let _ = (time_ms, point);
        todo!("fill: evict front when full, push back")
    }

    /// Drops points laid more than `max_age_ms` before `now_ms`
    /// (wrapping difference).
    pub fn expire(&mut self, now_ms: i32, max_age_ms: i32) {
        let _ = (now_ms, max_age_ms);
        todo!("fill: pop front while now - time > max_age")
    }

    /// Points oldest first, with mutable access so the game can fade or
    /// scroll them. Contiguous without allocating.
    pub fn points_mut(&mut self) -> &mut [RibbonPoint] {
        self.points.make_contiguous()
    }

    /// The time each point was laid, aligned with [`Self::points_mut`].
    pub fn times(&mut self) -> &[i32] {
        self.times.make_contiguous()
    }

    /// [`emit_ribbon`] over the trail, oldest first.
    pub fn emit(
        &mut self,
        scene: &mut dyn Scene,
        shader: ShaderHandle,
        view_origin: Vec3,
    ) -> usize {
        let _ = (scene, shader, view_origin);
        todo!("fill: emit_ribbon over make_contiguous")
    }
}
