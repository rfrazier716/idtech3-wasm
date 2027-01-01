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
    if points.len() < 2 {
        return 0;
    }
    // A point's own side, or None when degenerate (module docs).
    let raw_side = |index: usize| -> Option<Vec3> {
        let point = points[index].origin;
        let tangent = if index == 0 {
            deterministic_math::sub(points[1].origin, point)
        } else if index + 1 == points.len() {
            deterministic_math::sub(point, points[index - 1].origin)
        } else {
            deterministic_math::sub(points[index + 1].origin, points[index - 1].origin)
        };
        let view_dir = deterministic_math::sub(point, view_origin);
        let crossed = deterministic_math::cross(view_dir, tangent);
        let (side, length) = deterministic_math::normalize(crossed);
        if length > 0.0 && length.is_finite() {
            Some(side)
        } else {
            None
        }
    };
    // Leading degenerate points borrow the first valid side; with no
    // valid side at all nothing is emitted.
    let Some(first_side) = (0..points.len()).find_map(raw_side) else {
        return 0;
    };
    let vertex = |point: &RibbonPoint, side: Vec3, sign: f32, t: f32| contracts::SceneVertex {
        xyz: deterministic_math::ma(point.origin, sign * point.half_width, side),
        st: [point.u, t],
        modulate: point.rgba,
    };
    let mut submitted = 0usize;
    let mut prev_side = raw_side(0).unwrap_or(first_side);
    for index in 1..points.len() {
        let side = raw_side(index).unwrap_or(prev_side);
        let a = &points[index - 1];
        let b = &points[index];
        // Fan order a+, a-, b-, b+; the b edge is recomputed as the
        // next quad's a edge from the same side, bit for bit.
        let quad = [
            vertex(a, prev_side, 1.0, 0.0),
            vertex(a, prev_side, -1.0, 1.0),
            vertex(b, side, -1.0, 1.0),
            vertex(b, side, 1.0, 0.0),
        ];
        scene.add_poly(shader, &quad);
        submitted += 1;
        prev_side = side;
    }
    submitted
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
        let mut points = VecDeque::new();
        let _ = points.try_reserve_exact(capacity);
        let mut times = VecDeque::new();
        let _ = times.try_reserve_exact(capacity);
        Self {
            points,
            times,
            capacity,
        }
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
        if self.capacity == 0 {
            return;
        }
        if self.points.len() >= self.capacity {
            self.points.pop_front();
            self.times.pop_front();
        }
        self.points.push_back(point);
        self.times.push_back(time_ms);
    }

    /// Drops points laid more than `max_age_ms` before `now_ms`
    /// (wrapping difference).
    pub fn expire(&mut self, now_ms: i32, max_age_ms: i32) {
        while let Some(&time) = self.times.front() {
            if now_ms.wrapping_sub(time) > max_age_ms {
                self.times.pop_front();
                self.points.pop_front();
            } else {
                break;
            }
        }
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
        emit_ribbon(scene, shader, self.points.make_contiguous(), view_origin)
    }
}
