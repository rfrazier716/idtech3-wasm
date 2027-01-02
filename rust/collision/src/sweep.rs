//! Swept traces, position tests, point contents, and BSP leaf queries.
use alloc::vec::Vec;
use core::array::from_fn;

use crate::capsule::{CapsuleSpec, sweep_capsule_pair, test_capsule_pair};
use crate::map::{
    BoxSide, Brush, CAPSULE, CONTENTS_BODY, Leaf, MapData, MapPlane, PatchSlot, SubModel, TempBox,
};
use crate::patch::{CLIP_EPSILON, PatchMesh};
use crate::polygon::Plane;
use crate::vector::{Bounds, Vec3};

const POSITION_LEAF_CAP: usize = 1024;
const NON_AXIAL_OFFSET: f32 = 2048.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TracePlane {
    pub normal: Vec3,
    pub dist: f32,
    pub plane_type: u8,
    pub sign_mask: u8,
}

impl From<MapPlane> for TracePlane {
    fn from(p: MapPlane) -> Self {
        Self {
            normal: p.normal,
            dist: p.dist,
            plane_type: p.plane_type,
            sign_mask: p.sign_mask,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trace {
    pub all_solid: bool,
    pub start_solid: bool,
    pub fraction: f32,
    pub end_pos: Vec3,
    pub plane: TracePlane,
    pub surface_flags: i32,
    pub contents: i32,
    pub entity_num: i32,
}

impl Trace {
    pub(crate) fn clear_miss() -> Self {
        Self {
            fraction: 1.0,
            ..Self::default()
        }
    }
}

/// Work counters matching C's `c_traces`, `c_brush_traces`, `c_patch_traces`,
/// and `c_pointcontents`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effort {
    pub traces: u32,
    pub brush_traces: u32,
    pub patch_traces: u32,
    pub point_lookups: u32,
}

/// Sweep parameters passed by the caller.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub start: Vec3,
    pub end: Vec3,
    pub bounds: Bounds,
    pub mask: i32,
    pub capsule: bool,
}

/// Translation and optional orthonormal rotation basis `[forward, -right, up]`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pose {
    pub origin: Vec3,
    pub axes: Option<[Vec3; 3]>,
}

/// Axes `[forward, left, up]` for a brush entity's angles (pitch, yaw,
/// roll in degrees), or `None` when it is not turned. Single-precision
/// products in the stock order; the turn is observable in every trace
/// against a rotating door or platform. `trig` answers `(sin, cos)` of an
/// angle in radians.
pub fn entity_axes(angles: [f32; 3], trig: &dyn Fn(f64) -> (f64, f64)) -> Option<[Vec3; 3]> {
    if angles.iter().all(|&a| a == 0.0) {
        return None;
    }
    let turn = |degrees: f32| {
        let radians = (f64::from(degrees) * (core::f64::consts::PI * 2.0 / 360.0)) as f32;
        let (s, c) = trig(f64::from(radians));
        (s as f32, c as f32)
    };
    let (sp, cp) = turn(angles[0]);
    let (sy, cy) = turn(angles[1]);
    let (sr, cr) = turn(angles[2]);
    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    ];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    Some([Vec3(forward), Vec3(right.map(|v| -v)), Vec3(up)])
}

/// Runtime rules derived from engine cvars (`cm_noCurves`, `cm_playerCurveClip`,
/// `r_debugSurfaceUpdate`).
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub no_curves: bool,
    pub point_curve_clip: bool,
    pub record_debug: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            no_curves: false,
            point_curve_clip: true,
            record_debug: true,
        }
    }
}

/// Summary returned by a box-to-leaves query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub count: usize,
    pub last_leaf: usize,
    pub overflowed: bool,
}

/// Patch surface and facet hit during a trace (for `CM_DrawDebugSurface`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugHit {
    pub surface: usize,
    pub facet: usize,
}

/// Complete output of one sweep query.
#[derive(Clone, Copy, Debug)]
pub struct SweepOutcome {
    pub trace: Trace,
    pub effort: Effort,
    pub debug_hit: Option<DebugHit>,
    /// Set only on the legacy bbox-vs-capsule path, which updates the temp box.
    pub temp_box_override: Option<Bounds>,
}

/// Caller-owned reusable buffers so steady-state queries allocate nothing.
#[derive(Default)]
pub struct Scratch {
    generation: u32,
    brush_marks: Vec<u32>,
    patch_marks: Vec<u32>,
    position_leaves: Vec<usize>,
    point_front: Vec<bool>,
    point_hit: Vec<f32>,
}

impl Scratch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn prepare_for(&mut self, space: &crate::space::Space) {
        if let Some(map) = space.map_data() {
            self.prepare(map);
        }
    }

    pub(crate) fn prepare(&mut self, map: &MapData) {
        self.generation = 0;
        self.brush_marks.clear();
        self.brush_marks.resize(map.brushes.len(), 0);
        self.patch_marks.clear();
        self.patch_marks.resize(map.patches.len(), 0);
        self.position_leaves.clear();
        if self.position_leaves.capacity() < POSITION_LEAF_CAP {
            self.position_leaves
                .reserve(POSITION_LEAF_CAP - self.position_leaves.capacity());
        }
        self.point_front.clear();
        if self.point_front.capacity() < map.max_patch_planes {
            self.point_front
                .reserve(map.max_patch_planes - self.point_front.capacity());
        }
        self.point_hit.clear();
        if self.point_hit.capacity() < map.max_patch_planes {
            self.point_hit
                .reserve(map.max_patch_planes - self.point_hit.capacity());
        }
    }

    fn next_generation(&mut self, brushes: usize, patches: usize) -> u32 {
        if self.brush_marks.len() < brushes {
            self.brush_marks.resize(brushes, 0);
        }
        if self.patch_marks.len() < patches {
            self.patch_marks.resize(patches, 0);
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.brush_marks.fill(0);
            self.patch_marks.fill(0);
            self.generation = 1;
        }
        self.generation
    }
}

pub(crate) enum Target<'a> {
    World,
    SubModel { index: i32, model: &'a SubModel },
    TempBox,
}

#[derive(Clone, Copy)]
struct Probe {
    start: Vec3,
    end: Vec3,
    size: Bounds,
    offsets: [Vec3; 8],
    extents: Vec3,
    bounds: Bounds,
    model_origin: Vec3,
    mask: i32,
    is_point: bool,
    capsule: Option<CapsuleSpec>,
}

impl Probe {
    fn new(
        start: Vec3,
        end: Vec3,
        bounds: Bounds,
        mask: i32,
        model_origin: Vec3,
        capsule: Option<CapsuleSpec>,
    ) -> Self {
        let (center, size) = bounds.centered();
        let start_c = start + center;
        let end_c = end + center;
        let offsets = corner_offsets(size);

        let swept_bounds = match capsule {
            Some(spec) => Bounds {
                mins: Vec3(from_fn(|i| {
                    let lo = if start_c[i] < end_c[i] {
                        start_c[i]
                    } else {
                        end_c[i]
                    };
                    (f64::from(lo) - f64::from(spec.offset[i]).abs() - f64::from(spec.radius))
                        as f32
                })),
                maxs: Vec3(from_fn(|i| {
                    let hi = if start_c[i] < end_c[i] {
                        end_c[i]
                    } else {
                        start_c[i]
                    };
                    (f64::from(hi) + f64::from(spec.offset[i]).abs() + f64::from(spec.radius))
                        as f32
                })),
            },
            None => Bounds {
                mins: Vec3(from_fn(|i| {
                    let lo = if start_c[i] < end_c[i] {
                        start_c[i]
                    } else {
                        end_c[i]
                    };
                    lo + size.mins[i]
                })),
                maxs: Vec3(from_fn(|i| {
                    let hi = if start_c[i] < end_c[i] {
                        end_c[i]
                    } else {
                        start_c[i]
                    };
                    hi + size.maxs[i]
                })),
            },
        };

        Self {
            start: start_c,
            end: end_c,
            size,
            offsets,
            extents: Vec3::ZERO,
            bounds: swept_bounds,
            model_origin,
            mask,
            is_point: false,
            capsule,
        }
    }
}

fn corner_offsets(size: Bounds) -> [Vec3; 8] {
    from_fn(|bits| {
        Vec3([
            if (bits & 1) != 0 {
                size.maxs[0]
            } else {
                size.mins[0]
            },
            if (bits & 2) != 0 {
                size.maxs[1]
            } else {
                size.mins[1]
            },
            if (bits & 4) != 0 {
                size.maxs[2]
            } else {
                size.mins[2]
            },
        ])
    })
}

pub(crate) fn point_leaf(map: &MapData, point: Vec3) -> (usize, Effort) {
    let mut node_idx: i32 = 0;
    while node_idx >= 0 {
        let node = &map.nodes[node_idx as usize];
        let d = map.planes[node.plane].point_distance(point);
        node_idx = if d < 0.0 {
            node.children[1]
        } else {
            node.children[0]
        };
    }
    (
        (-1 - node_idx) as usize,
        Effort {
            point_lookups: 1,
            ..Effort::default()
        },
    )
}

pub(crate) fn leaves_in_box(map: &MapData, bounds: Bounds, leaves: &mut [usize]) -> Touched {
    let mut collector = LeafCollector {
        map,
        bounds,
        leaves,
        count: 0,
        last_leaf: 0,
        overflowed: false,
    };
    collector.walk(0);
    Touched {
        count: collector.count,
        last_leaf: collector.last_leaf,
        overflowed: collector.overflowed,
    }
}

struct LeafCollector<'a, 'b> {
    map: &'a MapData,
    bounds: Bounds,
    leaves: &'b mut [usize],
    count: usize,
    last_leaf: usize,
    overflowed: bool,
}

impl LeafCollector<'_, '_> {
    fn walk(&mut self, mut node_idx: i32) {
        loop {
            if node_idx < 0 {
                let leaf_idx = (-1 - node_idx) as usize;
                if self.map.leaves[leaf_idx].cluster != -1 {
                    self.last_leaf = leaf_idx;
                }
                if self.count >= self.leaves.len() {
                    self.overflowed = true;
                } else {
                    self.leaves[self.count] = leaf_idx;
                    self.count += 1;
                }
                return;
            }
            let node = &self.map.nodes[node_idx as usize];
            match self.map.planes[node.plane].box_side(&self.bounds) {
                BoxSide::Front => node_idx = node.children[0],
                BoxSide::Back => node_idx = node.children[1],
                BoxSide::Both => {
                    self.walk(node.children[0]);
                    node_idx = node.children[1];
                }
            }
        }
    }
}

pub(crate) fn contents_at(
    map: &MapData,
    temp_box: &TempBox,
    point: Vec3,
    target: Target<'_>,
) -> (i32, Effort) {
    match target {
        Target::World => {
            let (leaf_idx, effort) = point_leaf(map, point);
            let leaf = &map.leaves[leaf_idx];
            let mut contents = 0_i32;
            for &brush_idx in &map.leaf_brushes[leaf.brushes.clone()] {
                if brush_contains_point(map, &map.brushes[brush_idx], point) {
                    contents |= map.brushes[brush_idx].contents;
                }
            }
            (contents, effort)
        }
        Target::SubModel { model, .. } => {
            let mut contents = 0_i32;
            for brush_idx in model.brushes.clone() {
                if brush_contains_point(map, &map.brushes[brush_idx], point) {
                    contents |= map.brushes[brush_idx].contents;
                }
            }
            (contents, Effort::default())
        }
        Target::TempBox => {
            let inside = temp_box.bounds.near_point(point, CLIP_EPSILON)
                && temp_box
                    .planes
                    .iter()
                    .all(|p| point.dot(p.normal) <= p.dist);
            (if inside { CONTENTS_BODY } else { 0 }, Effort::default())
        }
    }
}

fn brush_contains_point(map: &MapData, brush: &Brush, point: Vec3) -> bool {
    if !brush.bounds.near_point(point, CLIP_EPSILON) {
        return false;
    }
    for side in &map.brush_sides[brush.sides.clone()] {
        let plane = &map.planes[side.plane];
        if point.dot(plane.normal) > plane.dist {
            return false;
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_sweep(
    map: &MapData,
    temp_box: &TempBox,
    target: Target<'_>,
    sweep: Sweep,
    origin: Vec3,
    preset_capsule: Option<Option<CapsuleSpec>>,
    rules: Rules,
    scratch: &mut Scratch,
) -> SweepOutcome {
    let (_, sym) = sweep.bounds.centered();
    let capsule = match preset_capsule {
        Some(spec) => spec,
        None => sweep
            .capsule
            .then(|| CapsuleSpec::from_half_extents(sym.maxs)),
    };
    let mut probe = Probe::new(
        sweep.start,
        sweep.end,
        sweep.bounds,
        sweep.mask,
        origin,
        capsule,
    );
    let generation = scratch.next_generation(map.brushes.len(), map.patches.len());

    let mut runner = SweepRunner {
        map,
        rules,
        scratch,
        generation,
        probe,
        trace: Trace::clear_miss(),
        effort: Effort {
            traces: 1,
            ..Effort::default()
        },
        debug_hit: None,
        temp_box_override: None,
    };

    if sweep.start == sweep.end {
        match target {
            Target::World => runner.position_test_world(),
            Target::TempBox => runner.test_temp_box(temp_box),
            Target::SubModel { index, model } => {
                if index == CAPSULE {
                    runner.position_test_capsule_model(model.bounds);
                } else {
                    runner.test_submodel(model);
                }
            }
        }
    } else {
        if probe.size.mins == Vec3::ZERO {
            probe.is_point = true;
            probe.extents = Vec3::ZERO;
        } else {
            probe.is_point = false;
            probe.extents = probe.size.maxs;
        }
        runner.probe = probe;

        match target {
            Target::World => runner.walk_tree(0, 0.0, 1.0, probe.start, probe.end),
            Target::TempBox => runner.sweep_temp_box(temp_box),
            Target::SubModel { index, model } => {
                if index == CAPSULE {
                    runner.sweep_capsule_model(model.bounds);
                } else {
                    runner.sweep_submodel(model);
                }
            }
        }
    }

    if runner.trace.fraction == 1.0 {
        runner.trace.end_pos = sweep.end;
    } else {
        runner.trace.end_pos = sweep.start.toward(sweep.end, runner.trace.fraction);
    }

    SweepOutcome {
        trace: runner.trace,
        effort: runner.effort,
        debug_hit: runner.debug_hit,
        temp_box_override: runner.temp_box_override,
    }
}

struct SweepRunner<'a> {
    map: &'a MapData,
    rules: Rules,
    scratch: &'a mut Scratch,
    generation: u32,
    probe: Probe,
    trace: Trace,
    effort: Effort,
    debug_hit: Option<DebugHit>,
    temp_box_override: Option<Bounds>,
}

impl SweepRunner<'_> {
    fn position_test_world(&mut self) {
        let query = Bounds {
            mins: self.probe.start + self.probe.size.mins,
            maxs: self.probe.start + self.probe.size.maxs,
        }
        .grown(1.0);

        self.scratch.position_leaves.clear();
        self.collect_position_leaves(0, query);

        // Fresh generation after leaf collection, matching CM_PositionTest.
        self.generation = self
            .scratch
            .next_generation(self.map.brushes.len(), self.map.patches.len());

        let count = self.scratch.position_leaves.len();
        for idx in 0..count {
            let leaf_idx = self.scratch.position_leaves[idx];
            self.test_leaf(&self.map.leaves[leaf_idx]);
            if self.trace.all_solid {
                break;
            }
        }
    }

    fn collect_position_leaves(&mut self, mut node_idx: i32, query: Bounds) {
        loop {
            if node_idx < 0 {
                let leaf_idx = (-1 - node_idx) as usize;
                if self.scratch.position_leaves.len() < POSITION_LEAF_CAP {
                    self.scratch.position_leaves.push(leaf_idx);
                }
                return;
            }
            let node = &self.map.nodes[node_idx as usize];
            match self.map.planes[node.plane].box_side(&query) {
                BoxSide::Front => node_idx = node.children[0],
                BoxSide::Back => node_idx = node.children[1],
                BoxSide::Both => {
                    self.collect_position_leaves(node.children[0], query);
                    node_idx = node.children[1];
                }
            }
        }
    }

    fn test_leaf(&mut self, leaf: &Leaf) {
        for &brush_idx in &self.map.leaf_brushes[leaf.brushes.clone()] {
            if !self.mark_brush(brush_idx) {
                continue;
            }
            let brush = &self.map.brushes[brush_idx];
            if (brush.contents & self.probe.mask) == 0 {
                continue;
            }
            self.test_brush(brush);
            if self.trace.all_solid {
                return;
            }
        }

        if !self.rules.no_curves {
            for &surf_idx in &self.map.leaf_surfaces[leaf.surfaces.clone()] {
                let Some(patch) = self.map.patches[surf_idx].as_ref() else {
                    continue;
                };
                if !self.mark_patch(surf_idx) {
                    continue;
                }
                if (patch.contents & self.probe.mask) == 0 {
                    continue;
                }
                if self.position_in_patch(&patch.mesh) {
                    self.trace.start_solid = true;
                    self.trace.all_solid = true;
                    self.trace.fraction = 0.0;
                    self.trace.contents = patch.contents;
                    return;
                }
            }
        }
    }

    fn test_submodel(&mut self, model: &SubModel) {
        for brush_idx in model.brushes.clone() {
            if !self.mark_brush(brush_idx) {
                continue;
            }
            let brush = &self.map.brushes[brush_idx];
            if (brush.contents & self.probe.mask) == 0 {
                continue;
            }
            self.test_brush(brush);
            if self.trace.all_solid {
                return;
            }
        }

        if !self.rules.no_curves {
            for surf_idx in model.surfaces.clone() {
                let Some(patch) = self.map.patches[surf_idx].as_ref() else {
                    continue;
                };
                if !self.mark_patch(surf_idx) {
                    continue;
                }
                if (patch.contents & self.probe.mask) == 0 {
                    continue;
                }
                if self.position_in_patch(&patch.mesh) {
                    self.trace.start_solid = true;
                    self.trace.all_solid = true;
                    self.trace.fraction = 0.0;
                    self.trace.contents = patch.contents;
                    return;
                }
            }
        }
    }

    fn test_temp_box(&mut self, temp_box: &TempBox) {
        if (CONTENTS_BODY & self.probe.mask) == 0 {
            return;
        }
        // Temp box has only 6 axial sides, so AABB overlap is the entire test.
        if self.probe.bounds.overlaps(&temp_box.bounds) {
            self.trace.start_solid = true;
            self.trace.all_solid = true;
            self.trace.fraction = 0.0;
            self.trace.contents = CONTENTS_BODY;
        }
    }

    fn position_test_capsule_model(&mut self, target_bounds: Bounds) {
        if let Some(mover) = self.probe.capsule {
            self.trace = test_capsule_pair(self.probe.start, mover, target_bounds, self.trace);
            return;
        }
        // Swap roles: trace the target capsule against a temp box of our mover's size.
        let (offset, sym) = target_bounds.centered();
        self.probe.start = self.probe.start - offset;
        self.probe.end = self.probe.end - offset;
        self.probe.capsule = Some(CapsuleSpec::from_half_extents(sym.maxs));
        let box_bounds = self.probe.size;
        self.temp_box_override = Some(box_bounds);
        let temp = TempBox::from_bounds(box_bounds);
        self.test_temp_box(&temp);
    }

    fn sweep_capsule_model(&mut self, target_bounds: Bounds) {
        if let Some(mover) = self.probe.capsule {
            self.trace = sweep_capsule_pair(
                self.probe.start,
                self.probe.end,
                self.probe.bounds,
                mover,
                target_bounds,
                self.probe.model_origin,
                self.trace,
            );
            return;
        }
        let (offset, sym) = target_bounds.centered();
        self.probe.start = self.probe.start - offset;
        self.probe.end = self.probe.end - offset;
        self.probe.capsule = Some(CapsuleSpec::from_half_extents(sym.maxs));
        let box_bounds = self.probe.size;
        self.temp_box_override = Some(box_bounds);
        let temp = TempBox::from_bounds(box_bounds);
        self.sweep_temp_box(&temp);
    }

    fn test_brush(&mut self, brush: &Brush) {
        if brush.sides.is_empty() {
            return;
        }
        if !self.probe.bounds.overlaps(&brush.bounds) {
            return;
        }
        let extra_sides = if brush.sides.len() > 6 {
            &self.map.brush_sides[brush.sides.start + 6..brush.sides.end]
        } else {
            &[]
        };

        if let Some(spec) = self.probe.capsule {
            for side in extra_sides {
                let plane = &self.map.planes[side.plane];
                let dist = plane.dist + spec.radius;
                let startp = if plane.normal.dot(spec.offset) > 0.0 {
                    self.probe.start - spec.offset
                } else {
                    self.probe.start + spec.offset
                };
                if startp.dot(plane.normal) - dist > 0.0 {
                    return;
                }
            }
        } else {
            for side in extra_sides {
                let plane = &self.map.planes[side.plane];
                let dist =
                    plane.dist - self.probe.offsets[plane.sign_mask as usize].dot(plane.normal);
                if self.probe.start.dot(plane.normal) - dist > 0.0 {
                    return;
                }
            }
        }

        self.trace.start_solid = true;
        self.trace.all_solid = true;
        self.trace.fraction = 0.0;
        self.trace.contents = brush.contents;
    }

    fn walk_tree(&mut self, node_idx: i32, p1f: f32, p2f: f32, p1: Vec3, p2: Vec3) {
        if self.trace.fraction <= p1f {
            return;
        }
        if node_idx < 0 {
            self.sweep_leaf(&self.map.leaves[(-1 - node_idx) as usize]);
            return;
        }

        let node = &self.map.nodes[node_idx as usize];
        let plane = &self.map.planes[node.plane];
        let (t1, t2, offset) = if plane.plane_type < 3 {
            let axis = plane.plane_type as usize;
            (
                p1[axis] - plane.dist,
                p2[axis] - plane.dist,
                self.probe.extents[axis],
            )
        } else {
            (
                plane.normal.dot(p1) - plane.dist,
                plane.normal.dot(p2) - plane.dist,
                if self.probe.is_point {
                    0.0
                } else {
                    NON_AXIAL_OFFSET
                },
            )
        };

        if t1 >= offset + 1.0 && t2 >= offset + 1.0 {
            self.walk_tree(node.children[0], p1f, p2f, p1, p2);
            return;
        }
        if t1 < -offset - 1.0 && t2 < -offset - 1.0 {
            self.walk_tree(node.children[1], p1f, p2f, p1, p2);
            return;
        }

        let (side, frac, frac2) = if t1 < t2 {
            let idist = (1.0_f64 / f64::from(t1 - t2)) as f32;
            // Preserves Q3's `+ CLIP_EPSILON` on both split fractions when `t1 < t2`.
            let f2 = ((f64::from(t1 + offset) + CLIP_EPSILON) * f64::from(idist)) as f32;
            let f1 = ((f64::from(t1 - offset) + CLIP_EPSILON) * f64::from(idist)) as f32;
            (1usize, f1, f2)
        } else if t1 > t2 {
            let idist = (1.0_f64 / f64::from(t1 - t2)) as f32;
            let f2 = ((f64::from(t1 - offset) - CLIP_EPSILON) * f64::from(idist)) as f32;
            let f1 = ((f64::from(t1 + offset) + CLIP_EPSILON) * f64::from(idist)) as f32;
            (0usize, f1, f2)
        } else {
            (0usize, 1.0_f32, 0.0_f32)
        };

        let f1 = clamp01(frac);
        let midf1 = p1f + (p2f - p1f) * f1;
        let mid1 = p1.toward(p2, f1);
        self.walk_tree(node.children[side], p1f, midf1, p1, mid1);

        let f2 = clamp01(frac2);
        let midf2 = p1f + (p2f - p1f) * f2;
        let mid2 = p1.toward(p2, f2);
        self.walk_tree(node.children[side ^ 1], midf2, p2f, mid2, p2);
    }

    fn sweep_leaf(&mut self, leaf: &Leaf) {
        for &brush_idx in &self.map.leaf_brushes[leaf.brushes.clone()] {
            if !self.mark_brush(brush_idx) {
                continue;
            }
            let brush = &self.map.brushes[brush_idx];
            if (brush.contents & self.probe.mask) == 0 {
                continue;
            }
            if !self.probe.bounds.near(&brush.bounds, CLIP_EPSILON) {
                continue;
            }
            self.sweep_brush(brush);
            if self.trace.fraction == 0.0 {
                return;
            }
        }

        if !self.rules.no_curves {
            for &surf_idx in &self.map.leaf_surfaces[leaf.surfaces.clone()] {
                let Some(patch) = self.map.patches[surf_idx].as_ref() else {
                    continue;
                };
                if !self.mark_patch(surf_idx) {
                    continue;
                }
                if (patch.contents & self.probe.mask) == 0 {
                    continue;
                }
                self.sweep_patch(surf_idx, patch);
                if self.trace.fraction == 0.0 {
                    return;
                }
            }
        }
    }

    fn sweep_submodel(&mut self, model: &SubModel) {
        for brush_idx in model.brushes.clone() {
            if !self.mark_brush(brush_idx) {
                continue;
            }
            let brush = &self.map.brushes[brush_idx];
            if (brush.contents & self.probe.mask) == 0 {
                continue;
            }
            if !self.probe.bounds.near(&brush.bounds, CLIP_EPSILON) {
                continue;
            }
            self.sweep_brush(brush);
            if self.trace.fraction == 0.0 {
                return;
            }
        }

        if !self.rules.no_curves {
            for surf_idx in model.surfaces.clone() {
                let Some(patch) = self.map.patches[surf_idx].as_ref() else {
                    continue;
                };
                if !self.mark_patch(surf_idx) {
                    continue;
                }
                if (patch.contents & self.probe.mask) == 0 {
                    continue;
                }
                self.sweep_patch(surf_idx, patch);
                if self.trace.fraction == 0.0 {
                    return;
                }
            }
        }
    }

    fn sweep_temp_box(&mut self, temp_box: &TempBox) {
        if (CONTENTS_BODY & self.probe.mask) == 0 {
            return;
        }
        if !self.probe.bounds.near(&temp_box.bounds, CLIP_EPSILON) {
            return;
        }
        let sides = temp_box.planes.iter().map(|&plane| (plane, 0_i32));
        self.sweep_convex_sides(sides, CONTENTS_BODY);
    }

    fn sweep_brush(&mut self, brush: &Brush) {
        if brush.sides.is_empty() {
            return;
        }
        let sides = self.map.brush_sides[brush.sides.clone()]
            .iter()
            .map(|side| (self.map.planes[side.plane], side.surface_flags));
        self.sweep_convex_sides(sides, brush.contents);
    }

    fn sweep_convex_sides(
        &mut self,
        sides: impl IntoIterator<Item = (MapPlane, i32)>,
        contents: i32,
    ) {
        self.effort.brush_traces += 1;

        let mut enter_frac = -1.0_f32;
        let mut leave_frac = 1.0_f32;
        let mut clip_plane = None;
        let mut lead_flags = 0_i32;
        let mut start_out = false;
        let mut get_out = false;

        for (plane, surface_flags) in sides {
            let (d1, d2) = if let Some(spec) = self.probe.capsule {
                let dist = plane.dist + spec.radius;
                let (startp, endp) = if plane.normal.dot(spec.offset) > 0.0 {
                    (self.probe.start - spec.offset, self.probe.end - spec.offset)
                } else {
                    (self.probe.start + spec.offset, self.probe.end + spec.offset)
                };
                (
                    startp.dot(plane.normal) - dist,
                    endp.dot(plane.normal) - dist,
                )
            } else {
                let dist =
                    plane.dist - self.probe.offsets[plane.sign_mask as usize].dot(plane.normal);
                (
                    self.probe.start.dot(plane.normal) - dist,
                    self.probe.end.dot(plane.normal) - dist,
                )
            };

            if d2 > 0.0 {
                get_out = true;
            }
            if d1 > 0.0 {
                start_out = true;
            }
            if d1 > 0.0 && (f64::from(d2) >= CLIP_EPSILON || d2 >= d1) {
                return;
            }
            if d1 <= 0.0 && d2 <= 0.0 {
                continue;
            }

            if d1 > d2 {
                let mut f = ((f64::from(d1) - CLIP_EPSILON) / f64::from(d1 - d2)) as f32;
                if f < 0.0 {
                    f = 0.0;
                }
                if f > enter_frac {
                    enter_frac = f;
                    clip_plane = Some(plane);
                    lead_flags = surface_flags;
                }
            } else {
                let mut f = ((f64::from(d1) + CLIP_EPSILON) / f64::from(d1 - d2)) as f32;
                if f > 1.0 {
                    f = 1.0;
                }
                if f < leave_frac {
                    leave_frac = f;
                }
            }
        }

        if !start_out {
            self.trace.start_solid = true;
            if !get_out {
                self.trace.all_solid = true;
                self.trace.fraction = 0.0;
                self.trace.contents = contents;
            }
            return;
        }

        if enter_frac < leave_frac && enter_frac > -1.0 && enter_frac < self.trace.fraction {
            if enter_frac < 0.0 {
                enter_frac = 0.0;
            }
            self.trace.fraction = enter_frac;
            if let Some(plane) = clip_plane {
                self.trace.plane = plane.into();
                self.trace.surface_flags = lead_flags;
            }
            self.trace.contents = contents;
        }
    }

    fn sweep_patch(&mut self, surf_idx: usize, patch: &PatchSlot) {
        self.effort.patch_traces += 1;
        let before = self.trace.fraction;
        if self.probe.bounds.near(&patch.mesh.bounds, CLIP_EPSILON) {
            if self.probe.is_point {
                self.sweep_point_patch(surf_idx, &patch.mesh);
            } else {
                self.sweep_volume_patch(surf_idx, &patch.mesh);
            }
        }
        if self.trace.fraction < before {
            self.trace.surface_flags = patch.surface_flags;
            self.trace.contents = patch.contents;
        }
    }

    fn sweep_point_patch(&mut self, surf_idx: usize, mesh: &PatchMesh) {
        if !self.rules.point_curve_clip || !self.probe.is_point {
            return;
        }

        self.scratch.point_front.clear();
        self.scratch.point_hit.clear();
        for pp in &mesh.planes {
            let offset = self.probe.offsets[pp.sign_mask as usize].dot(pp.plane.normal);
            let d1 = self.probe.start.dot(pp.plane.normal) - pp.plane.dist + offset;
            let d2 = self.probe.end.dot(pp.plane.normal) - pp.plane.dist + offset;
            self.scratch.point_front.push(d1 > 0.0);
            let t = if d1 == d2 {
                99999.0
            } else {
                let raw = d1 / (d1 - d2);
                if raw <= 0.0 { 99999.0 } else { raw }
            };
            self.scratch.point_hit.push(t);
        }

        for (fi, facet) in mesh.facets.iter().enumerate() {
            if !self.scratch.point_front[facet.surface] {
                continue;
            }
            let intersect = self.scratch.point_hit[facet.surface];
            if intersect < 0.0 || intersect > self.trace.fraction {
                continue;
            }

            let mut inside = true;
            for border in mesh.facet_borders(facet) {
                let k = border.plane;
                if self.scratch.point_front[k] ^ border.inward {
                    if self.scratch.point_hit[k] > intersect {
                        inside = false;
                        break;
                    }
                } else if self.scratch.point_hit[k] < intersect {
                    inside = false;
                    break;
                }
            }

            if inside {
                if self.rules.record_debug {
                    self.debug_hit = Some(DebugHit {
                        surface: surf_idx,
                        facet: fi,
                    });
                }
                let pp = &mesh.planes[facet.surface];
                let offset = self.probe.offsets[pp.sign_mask as usize].dot(pp.plane.normal);
                let d1 = self.probe.start.dot(pp.plane.normal) - pp.plane.dist + offset;
                let d2 = self.probe.end.dot(pp.plane.normal) - pp.plane.dist + offset;
                let mut frac = ((f64::from(d1) - CLIP_EPSILON) / f64::from(d1 - d2)) as f32;
                if frac < 0.0 {
                    frac = 0.0;
                }
                self.trace.fraction = frac;
                self.trace.plane.normal = pp.plane.normal;
                self.trace.plane.dist = pp.plane.dist;
            }
        }
    }

    fn sweep_volume_patch(&mut self, surf_idx: usize, mesh: &PatchMesh) {
        for (fi, facet) in mesh.facets.iter().enumerate() {
            let mut enter = -1.0_f32;
            let mut leave = 1.0_f32;
            let mut hit_border: Option<usize> = None;
            let mut best_plane = Plane {
                normal: Vec3::ZERO,
                dist: 0.0,
            };

            let sp = &mesh.planes[facet.surface];
            let (surf_plane, startp, endp) = self.adjust_surface_plane(sp.plane, sp.sign_mask);
            match clip_facet_interval(surf_plane, startp, endp, enter, leave) {
                FacetStep::Outside => continue,
                FacetStep::Updated {
                    enter: e,
                    leave: l,
                    hit,
                } => {
                    enter = e;
                    leave = l;
                    if hit {
                        best_plane = surf_plane;
                    }
                }
            }

            let borders = mesh.facet_borders(facet);
            let mut rejected = false;
            for (j, border) in borders.iter().enumerate() {
                let bp = &mesh.planes[border.plane];
                let oriented = if border.inward {
                    bp.plane.flipped()
                } else {
                    bp.plane
                };
                let (adj_plane, startp, endp) = self.adjust_border_plane(oriented, bp.sign_mask);
                match clip_facet_interval(adj_plane, startp, endp, enter, leave) {
                    FacetStep::Outside => {
                        rejected = true;
                        break;
                    }
                    FacetStep::Updated {
                        enter: e,
                        leave: l,
                        hit,
                    } => {
                        enter = e;
                        leave = l;
                        if hit {
                            hit_border = Some(j);
                            best_plane = adj_plane;
                        }
                    }
                }
            }

            if rejected {
                continue;
            }
            if hit_border == borders.len().checked_sub(1) {
                continue;
            }

            if enter < leave && enter >= 0.0 && enter < self.trace.fraction {
                if self.rules.record_debug {
                    self.debug_hit = Some(DebugHit {
                        surface: surf_idx,
                        facet: fi,
                    });
                }
                self.trace.fraction = enter;
                self.trace.plane.normal = best_plane.normal;
                self.trace.plane.dist = best_plane.dist;
            }
        }
    }

    fn position_in_patch(&self, mesh: &PatchMesh) -> bool {
        if self.probe.is_point {
            return false;
        }
        for facet in &mesh.facets {
            let sp = &mesh.planes[facet.surface];
            let (surf_plane, startp, _) = self.adjust_surface_plane(sp.plane, sp.sign_mask);
            if surf_plane.distance(startp) > 0.0 {
                continue;
            }
            let mut outside = false;
            for border in mesh.facet_borders(facet) {
                let bp = &mesh.planes[border.plane];
                let oriented = if border.inward {
                    bp.plane.flipped()
                } else {
                    bp.plane
                };
                let (adj_plane, startp, _) = self.adjust_border_plane(oriented, bp.sign_mask);
                if adj_plane.distance(startp) > 0.0 {
                    outside = true;
                    break;
                }
            }
            if !outside {
                return true;
            }
        }
        false
    }

    fn adjust_surface_plane(&self, mut plane: Plane, sign_mask: u8) -> (Plane, Vec3, Vec3) {
        if let Some(spec) = self.probe.capsule {
            plane.dist += spec.radius;
            let (startp, endp) = if plane.normal.dot(spec.offset) > 0.0 {
                (self.probe.start - spec.offset, self.probe.end - spec.offset)
            } else {
                (self.probe.start + spec.offset, self.probe.end + spec.offset)
            };
            (plane, startp, endp)
        } else {
            let offset = self.probe.offsets[sign_mask as usize].dot(plane.normal);
            plane.dist -= offset;
            (plane, self.probe.start, self.probe.end)
        }
    }

    fn adjust_border_plane(&self, mut plane: Plane, base_sign_mask: u8) -> (Plane, Vec3, Vec3) {
        if let Some(spec) = self.probe.capsule {
            plane.dist += spec.radius;
            let (startp, endp) = if plane.normal.dot(spec.offset) > 0.0 {
                (self.probe.start - spec.offset, self.probe.end - spec.offset)
            } else {
                (self.probe.start + spec.offset, self.probe.end + spec.offset)
            };
            (plane, startp, endp)
        } else {
            // Preserves C's `fabs(offset)` expansion using the unflipped plane's sign mask.
            let offset = self.probe.offsets[base_sign_mask as usize].dot(plane.normal);
            plane.dist = (f64::from(plane.dist) + f64::from(offset).abs()) as f32;
            (plane, self.probe.start, self.probe.end)
        }
    }

    fn mark_brush(&mut self, idx: usize) -> bool {
        if self.scratch.brush_marks[idx] == self.generation {
            return false;
        }
        self.scratch.brush_marks[idx] = self.generation;
        true
    }

    fn mark_patch(&mut self, idx: usize) -> bool {
        if self.scratch.patch_marks[idx] == self.generation {
            return false;
        }
        self.scratch.patch_marks[idx] = self.generation;
        true
    }
}

enum FacetStep {
    Outside,
    Updated { enter: f32, leave: f32, hit: bool },
}

fn clip_facet_interval(
    plane: Plane,
    start: Vec3,
    end: Vec3,
    mut enter: f32,
    mut leave: f32,
) -> FacetStep {
    let d1 = plane.distance(start);
    let d2 = plane.distance(end);

    if d1 > 0.0 && (f64::from(d2) >= CLIP_EPSILON || d2 >= d1) {
        return FacetStep::Outside;
    }
    if d1 <= 0.0 && d2 <= 0.0 {
        return FacetStep::Updated {
            enter,
            leave,
            hit: false,
        };
    }

    let mut hit = false;
    if d1 > d2 {
        let mut f = ((f64::from(d1) - CLIP_EPSILON) / f64::from(d1 - d2)) as f32;
        if f < 0.0 {
            f = 0.0;
        }
        if f > enter {
            enter = f;
            hit = true;
        }
    } else {
        let mut f = ((f64::from(d1) + CLIP_EPSILON) / f64::from(d1 - d2)) as f32;
        if f > 1.0 {
            f = 1.0;
        }
        if f < leave {
            leave = f;
        }
    }
    FacetStep::Updated { enter, leave, hit }
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

#[cfg(test)]
mod axes_tests {
    use super::*;

    #[test]
    fn unturned_angles_give_no_axes_and_a_yaw_turns_forward() {
        // The test's own trigonometry: exact at the quarter turn.
        let trig = |x: f64| {
            if x.is_nan() { (x, x) } else { (1.0, 0.0) }
        };
        assert!(entity_axes([0.0, -0.0, 0.0], &trig).is_none());
        assert!(entity_axes([f32::NAN, 0.0, 0.0], &trig).is_some());
        let yaw = |x: f64| if x == 0.0 { (0.0, 1.0) } else { (1.0, 0.0) };
        let [f, l, u] = entity_axes([0.0, 90.0, 0.0], &yaw).unwrap();
        assert!(f.0[1] > 0.999 && l.0[0] < -0.999 && u.0[2] > 0.999);
    }
}
