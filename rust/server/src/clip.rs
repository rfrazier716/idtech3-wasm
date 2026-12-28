//! Entity clipping: what a server trace or contents probe hits among the
//! world and the linked entities (the game's `trap_Trace`,
//! `trap_TraceCapsule`, `trap_PointContents`, and the bots' traces).
//!
//! A probe asks the world first, then every entity the sector index files
//! near the probe, each through its own collision shape: the inline model of
//! a brush entity (turned by its angles), or a temporary box or capsule built
//! from its bounds. Entities are read when the probe reaches them, through a
//! closure, so the game's array stays the only copy of their state.
//!
//! Hit boxes are the exception: they are read from the engine's record of
//! what linking copied in (`link::LinkedBody`), never from the game. An
//! entity with linked boxes follows the body rules:
//!
//! 1. Skip it if the mask misses its `contents`, or if the pass-entity and
//!    owner rules exclude it (the stock gate, unchanged).
//! 2. Test the hull with the stock kernel when the mask includes
//!    `hull_contents`; a hull hit reports `hull_contents`.
//! 3. Test each box whose `contents` the mask includes with the oriented box
//!    kernel (`collision::OrientedBox::trace`): exact for points, never
//!    missing for swept boxes, stopping 0.125 units short as brushes do, and
//!    a start inside is a hit at fraction 0 with `start_solid`.
//!
//! Every other entity takes the stock path bit for bit. Point contents and
//! single-entity contact test hulls only.
use core::cmp::Ordering;

use collision::{Effort, HandleError, Pose, Rules, Scratch, Space, Sweep, Trace, TracePlane, Vec3};
use game_api::sdk_types::{BoxRef, Hit, HitList, TraceQuery};

use crate::link::{LinkedBody, LinkedBox};
use crate::sectors::{Bounds, Found, Sectors};
use crate::server::EntityData;

/// The entity number a trace reports for nothing hit.
pub const NO_ENTITY: i32 = 1023;
/// The entity number a trace reports for the world.
pub const WORLD_ENTITY: i32 = 1022;
/// The most entities one probe considers (`MAX_GENTITIES`).
pub const MAX_ENTITIES: usize = 1024;

/// How a solid entity takes up space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Brushes of the map's inline model with this index; turns with the
    /// entity's angles.
    Model(i32),
    /// An upright box with these bounds around the origin; never turns.
    Box(collision::Bounds),
    /// The capsule inside these bounds; never turns.
    Capsule(collision::Bounds),
}

/// What a probe needs to know about one entity, read from the game's array.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    /// The number the entity says it has (reported in a trace).
    pub number: i32,
    /// The entity that owns it (`ENTITYNUM_NONE` for none).
    pub owner: i32,
    /// The contents it is made of.
    pub contents: i32,
    pub shape: Shape,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
}

/// Why a probe stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipError {
    /// An entity names an inline model the map does not have.
    BadModel,
    /// The collision world refused a shape handle.
    Handle(HandleError),
}

impl From<HandleError> for ClipError {
    fn from(e: HandleError) -> Self {
        Self::Handle(e)
    }
}

/// A trace's nearest hit and, when that hit was a hit box, which one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxTrace {
    pub trace: Trace,
    /// `None` for the world, a hull, a brush model, an entity without
    /// boxes, and a miss.
    pub hit_box: Option<BoxRef>,
}

/// What probes cost so far: collision work and full area lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub effort: Effort,
    /// How many area matches a full list turned away (the stock server
    /// prints `SV_AreaEntities: MAXCOUNT` for each).
    pub overflows: u32,
}

impl Tally {
    fn add(&mut self, e: Effort) {
        self.effort.traces += e.traces;
        self.effort.brush_traces += e.brush_traces;
        self.effort.patch_traces += e.patch_traces;
        self.effort.point_lookups += e.point_lookups;
    }
}

/// The collision world as one probe sees it, with the entities' state
/// read through closures.
pub struct Scene<'a> {
    pub space: &'a mut Space,
    pub scratch: &'a mut Scratch,
    pub rules: Rules,
    /// The solid state of entity `n` (`n` may be any number the game
    /// passes, as the stock server reads it).
    pub solid: &'a dyn Fn(i32) -> Solid,
    /// The abs box entity `n` is filed under, for the area query.
    pub reach: &'a dyn Fn(u16) -> Bounds,
    /// The engine's per-entity records by number, read for linked hit
    /// boxes only (`EntityData::body`). An entity past the end, or with an
    /// empty body, is hull only; an empty slice makes every entity hull
    /// only, which is how contact and contents probes are built.
    pub records: &'a [EntityData],
    /// `(sin, cos)` of an angle in radians, the platform's.
    pub trig: &'a dyn Fn(f64) -> (f64, f64),
    pub tally: Tally,
}

impl<'a> Scene<'a> {
    /// The linked hit boxes of entity `n`, or `None` for hull only.
    fn body(&self, n: i32) -> Option<&'a LinkedBody> {
        let record = self.records.get(usize::try_from(n).ok()?)?;
        (!record.body.is_empty()).then_some(&record.body)
    }

    /// Axes `[forward, left, up]` for a brush entity's angles (pitch, yaw,
    /// roll in degrees), or `None` when it is not turned. Single-precision
    /// products in the stock order; the turn is observable in every trace
    /// against a rotating door or platform.
    fn axes(&self, angles: [f32; 3]) -> Option<[Vec3; 3]> {
        if angles.iter().all(|&a| a == 0.0) {
            return None;
        }
        let turn = |degrees: f32| {
            let radians = (f64::from(degrees) * (core::f64::consts::PI * 2.0 / 360.0)) as f32;
            let (s, c) = (self.trig)(f64::from(radians));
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

    /// Sweeps against one entity's shape where it stands. Building a box or
    /// capsule replaces the world's single temporary shape, as it always has.
    fn sweep_against(&mut self, sweep: Sweep, solid: &Solid) -> Result<Trace, ClipError> {
        let (handle, axes) = self.shape_handle(solid)?;
        let pose = Pose {
            origin: Vec3(solid.origin),
            axes,
        };
        let out = self
            .space
            .sweep_transformed(handle, sweep, pose, self.rules, self.scratch)?;
        self.space.record_outcome(&out);
        self.tally.add(out.effort);
        Ok(out.trace)
    }

    fn shape_handle(&mut self, solid: &Solid) -> Result<(i32, Option<[Vec3; 3]>), ClipError> {
        Ok(match solid.shape {
            Shape::Model(index) => (
                self.space
                    .submodel_handle(index)
                    .map_err(|_| ClipError::BadModel)?,
                self.axes(solid.angles),
            ),
            Shape::Box(bounds) => (self.space.set_temp_box(bounds, false).handle(), None),
            Shape::Capsule(bounds) => (self.space.set_temp_box(bounds, true).handle(), None),
        })
    }

    /// The entity a pass entity's owner rule skips: `None` when nothing is
    /// passed; an ownerless pass entity skips entities owned by -1.
    fn skip_owner(&self, pass: i32) -> Option<i32> {
        (pass != NO_ENTITY).then(|| {
            let owner = (self.solid)(pass).owner;
            if owner == NO_ENTITY { -1 } else { owner }
        })
    }

    /// Everything a whole move could touch, one unit wider on each side
    /// (moves stop an epsilon short of a surface).
    fn move_reach(sweep: &Sweep) -> Bounds {
        let (s, e, b) = (sweep.start.0, sweep.end.0, sweep.bounds);
        let mut reach = Bounds::default();
        for i in 0..3 {
            let (low, high) = if e[i] > s[i] {
                (s[i], e[i])
            } else {
                (e[i], s[i])
            };
            reach.mins[i] = low + b.mins.0[i] - 1.0;
            reach.maxs[i] = high + b.maxs.0[i] + 1.0;
        }
        reach
    }

    /// Lists the filed entities whose box meets `query`, into `found`.
    fn nearby(&mut self, sectors: &Sectors, query: &Bounds, found: &mut Found) {
        sectors.find(query, MAX_ENTITIES, self.reach, found);
        self.tally.overflows += found.overflows;
    }

    /// Sweeps against entity `number` alone (`SV_ClipToEntity`), whatever
    /// its link state. An entity of other contents is not looked at.
    pub fn contact(&mut self, sweep: Sweep, number: i32) -> Result<Trace, ClipError> {
        let solid = (self.solid)(number);
        if sweep.mask & solid.contents == 0 {
            return Ok(Trace {
                fraction: 1.0,
                ..Trace::default()
            });
        }
        let mut trace = self.sweep_against(sweep, &solid)?;
        if trace.fraction < 1.0 {
            trace.entity_num = solid.number;
        }
        Ok(trace)
    }

    /// Sweeps through the world, then through the entities filed near the
    /// move, skipping entity `pass`, what it owns, and what its owner owns
    /// (`SV_Trace`). The nearest hit wins; ties keep the earlier one.
    pub fn trace(
        &mut self,
        sectors: &Sectors,
        found: &mut Found,
        sweep: Sweep,
        pass: i32,
    ) -> Result<Trace, ClipError> {
        Ok(self.trace_with_box(sectors, found, sweep, pass)?.trace)
    }

    /// [`Scene::trace`], reporting the hit box the nearest hit was on. An
    /// entity with linked boxes answers through [`Scene::sweep_body`] and
    /// takes part in the same nearest-wins merge: strictly nearer replaces,
    /// so ties keep the earlier entity in sector walk order, and inside one
    /// entity the hull, then boxes in index order.
    pub fn trace_with_box(
        &mut self,
        sectors: &Sectors,
        found: &mut Found,
        sweep: Sweep,
        pass: i32,
    ) -> Result<BoxTrace, ClipError> {
        let world = self.space.sweep(0, sweep, self.rules, self.scratch)?;
        self.space.record_outcome(&world);
        self.tally.add(world.effort);
        let mut best = world.trace;
        let mut best_box = None;
        best.entity_num = if best.fraction != 1.0 {
            WORLD_ENTITY
        } else {
            NO_ENTITY
        };
        if best.fraction == 0.0 {
            // blocked at once by the world
            return Ok(BoxTrace {
                trace: best,
                hit_box: None,
            });
        }

        let reach = Self::move_reach(&sweep);
        self.nearby(sectors, &reach, found);

        // Without a pass entity nothing is skipped; an ownerless one skips
        // entities owned by -1 (none in practice, but the rule is the stock one).
        let skip = self.skip_owner(pass);
        for &number in &found.numbers {
            if best.all_solid {
                break;
            }
            let n = i32::from(number);
            let solid = (self.solid)(n);
            if let Some(pass_owner) = skip
                && (n == pass || solid.owner == pass || solid.owner == pass_owner)
            {
                continue; // itself, its missiles, its owner's other missiles
            }
            if sweep.mask & solid.contents == 0 {
                continue;
            }
            let (mut hit, hit_box) = match self.body(n) {
                Some(body) => {
                    let nearest = self.sweep_body(sweep, &solid, body)?;
                    (nearest.trace, nearest.hit_box)
                }
                None => (self.sweep_against(sweep, &solid)?, None),
            };
            if hit.all_solid {
                best.all_solid = true;
                hit.entity_num = solid.number;
            } else if hit.start_solid {
                best.start_solid = true;
                hit.entity_num = solid.number;
            }
            if hit.fraction < best.fraction {
                let started_inside = best.start_solid;
                hit.entity_num = solid.number;
                best = hit;
                best.start_solid |= started_inside;
                best_box = hit_box;
            }
        }
        Ok(BoxTrace {
            trace: best,
            hit_box: best_box,
        })
    }

    /// The nearest hit on one entity with linked boxes, in the shape
    /// `Scene::sweep_against` answers (fraction 1 and no box for a miss):
    /// the hull through the stock kernel when `sweep.mask` includes
    /// `body.hull_contents`, its `contents` reported as `hull_contents`;
    /// then each box whose `contents` the mask includes, through the
    /// oriented box kernel, as a trace with that box's `contents`, no
    /// surface flags, and the kernel's normal, fraction, end, and
    /// `start_solid`. Strictly nearer wins, so the hull wins a tie with a
    /// box and a lower index wins a tie between boxes.
    pub fn sweep_body(
        &mut self,
        sweep: Sweep,
        solid: &Solid,
        body: &LinkedBody,
    ) -> Result<BoxTrace, ClipError> {
        let mut best = Trace {
            fraction: 1.0,
            ..Trace::default()
        };
        let mut best_box = None;
        if sweep.mask & body.hull_contents != 0 {
            best = self.sweep_against(sweep, solid)?;
            if best.fraction < 1.0 || best.start_solid || best.all_solid {
                best.contents = body.hull_contents;
            }
        }
        for b in &body.boxes {
            if sweep.mask & b.contents == 0 {
                continue;
            }
            let Some(hit) = box_hit(&sweep, b) else {
                continue;
            };
            if hit.fraction < best.fraction {
                let started_inside = best.start_solid;
                best = box_trace(b, &hit);
                best.start_solid |= started_inside;
                best_box = Some(b.reference);
            }
        }
        Ok(BoxTrace {
            trace: best,
            hit_box: best_box,
        })
    }

    /// Every shape a swept box crosses, sorted, into `out` (cleared first,
    /// buffer reused). The `sdk_types::HitList` contract:
    ///
    /// - the world gives at most one entry, its nearest hit, as
    ///   [`WORLD_ENTITY`]; it does not stop the walk, so shapes past a wall
    ///   are listed unless `stop_mask` cuts them;
    /// - entities are the ones filed near the whole move, gated exactly as
    ///   [`Scene::trace`] gates them (pass, owner, `contents`);
    /// - an entity without boxes, and a brush entity, give at most one
    ///   entry, the stock kernel's hit;
    /// - an entity with boxes gives its hull (at most one entry, when the
    ///   mask includes `hull_contents`) and one entry per box crossed;
    /// - entries are sorted by [`hit_order`], then [`settle_hits`] applies
    ///   `stop_mask` and `max_hits`.
    ///
    /// No allocation once `found` and `out.hits` have grown.
    pub fn trace_hits(
        &mut self,
        sectors: &Sectors,
        found: &mut Found,
        query: &TraceQuery,
        out: &mut HitList,
    ) -> Result<(), ClipError> {
        out.clear();
        let sweep = Sweep {
            start: Vec3(query.start),
            end: Vec3(query.end),
            bounds: collision::Bounds {
                mins: Vec3(query.mins),
                maxs: Vec3(query.maxs),
            },
            mask: query.content_mask,
            capsule: false,
        };
        let world = self.space.sweep(0, sweep, self.rules, self.scratch)?;
        self.space.record_outcome(&world);
        self.tally.add(world.effort);
        if world.trace.fraction < 1.0 {
            out.hits.push(trace_hit(&world.trace, WORLD_ENTITY, None));
        }

        let reach = Self::move_reach(&sweep);
        self.nearby(sectors, &reach, found);
        let skip = self.skip_owner(query.pass_entity);
        for &number in &found.numbers {
            let n = i32::from(number);
            let solid = (self.solid)(n);
            if let Some(pass_owner) = skip
                && (n == query.pass_entity
                    || solid.owner == query.pass_entity
                    || solid.owner == pass_owner)
            {
                continue;
            }
            if sweep.mask & solid.contents == 0 {
                continue;
            }
            match self.body(n) {
                Some(body) => {
                    if sweep.mask & body.hull_contents != 0 {
                        let mut hull = self.sweep_against(sweep, &solid)?;
                        if hull.fraction < 1.0 {
                            hull.contents = body.hull_contents;
                            out.hits.push(trace_hit(&hull, solid.number, None));
                        }
                    }
                    for b in &body.boxes {
                        if sweep.mask & b.contents == 0 {
                            continue;
                        }
                        if let Some(hit) = box_hit(&sweep, b) {
                            out.hits.push(trace_hit(
                                &box_trace(b, &hit),
                                solid.number,
                                Some(b.reference),
                            ));
                        }
                    }
                }
                None => {
                    let hit = self.sweep_against(sweep, &solid)?;
                    if hit.fraction < 1.0 {
                        out.hits.push(trace_hit(&hit, solid.number, None));
                    }
                }
            }
        }
        out.hits.sort_unstable_by(hit_order);
        settle_hits(out, query.stop_mask, query.max_hits);
        Ok(())
    }

    /// The contents at `point`: the world's, joined with those of every
    /// entity filed there except `pass` (`SV_PointContents`). Entities are
    /// probed whatever they are made of.
    pub fn contents(
        &mut self,
        sectors: &Sectors,
        found: &mut Found,
        point: Vec3,
        pass: i32,
    ) -> Result<i32, ClipError> {
        let (mut contents, effort) = self.space.contents_at(point, 0)?;
        self.tally.add(effort);
        let here = Bounds {
            mins: point.0,
            maxs: point.0,
        };
        self.nearby(sectors, &here, found);
        for &number in &found.numbers {
            if i32::from(number) == pass {
                continue;
            }
            let solid = (self.solid)(i32::from(number));
            let (handle, axes) = self.shape_handle(&solid)?;
            let pose = Pose {
                origin: Vec3(solid.origin),
                axes,
            };
            let (theirs, effort) = self.space.contents_at_pose(point, handle, pose)?;
            self.tally.add(effort);
            contents |= theirs;
        }
        Ok(contents)
    }
}

/// Where a sweep first meets a linked box, through the oriented box kernel.
fn box_hit(sweep: &Sweep, b: &LinkedBox) -> Option<collision::OrientedHit> {
    b.shape.trace(sweep.start, sweep.end, sweep.bounds)
}

/// A kernel hit as a trace: the box's contents, no surface flags, and the
/// plane through the face entered.
fn box_trace(b: &LinkedBox, hit: &collision::OrientedHit) -> Trace {
    let n = hit.normal.0;
    // the box's reach along the normal, from its center, is the face's offset
    let reach: f32 = (0..3)
        .map(|i| {
            let a = b.shape.axes[i].0;
            (a[0] * n[0] + a[1] * n[1] + a[2] * n[2]).abs() * b.shape.half[i]
        })
        .sum();
    let c = b.shape.center.0;
    let dist = c[0] * n[0] + c[1] * n[1] + c[2] * n[2] + reach;
    let plane_type = (0..3)
        .find(|&i| n[i] == 1.0 || n[i] == -1.0)
        .map_or(3, |i| i as u8);
    let sign_mask = (0..3).fold(0u8, |m, i| m | (u8::from(n[i] < 0.0) << i));
    Trace {
        all_solid: false,
        start_solid: hit.start_solid,
        fraction: hit.fraction,
        end_pos: hit.end_pos,
        plane: TracePlane {
            normal: hit.normal,
            dist,
            plane_type,
            sign_mask,
        },
        surface_flags: 0,
        contents: b.contents,
        entity_num: 0,
    }
}

/// A trace as a list entry for `entity`.
fn trace_hit(t: &Trace, entity: i32, hit_box: Option<BoxRef>) -> Hit {
    Hit {
        entity,
        hit_box,
        fraction: t.fraction,
        end: t.end_pos.0,
        normal: t.plane.normal.0,
        contents: t.contents,
        surface_flags: t.surface_flags,
        start_solid: t.start_solid,
    }
}

/// The hit-list order: fraction ascending (`f32::total_cmp`), then entity
/// number with [`WORLD_ENTITY`] before every entity, then box index with
/// the hull (or the whole entity, `hit_box: None`) before box 0. One query
/// never lists the same (entity, box) twice, so this is a total order on
/// its entries and an unstable sort is deterministic, and allocation-free.
pub fn hit_order(a: &Hit, b: &Hit) -> Ordering {
    let entity = |h: &Hit| {
        if h.entity == WORLD_ENTITY {
            i64::MIN
        } else {
            i64::from(h.entity)
        }
    };
    let part = |h: &Hit| h.hit_box.map_or(-1, |b| i32::from(b.index));
    a.fraction
        .total_cmp(&b.fraction)
        .then_with(|| entity(a).cmp(&entity(b)))
        .then_with(|| part(a).cmp(&part(b)))
}

/// Apply the stop rules to a list already sorted by [`hit_order`]: cut
/// after the first hit whose `contents` meet `stop_mask` (kept; 0 never
/// stops), then keep at most `max_hits` (literal: 0 keeps none). Sets
/// `truncated` exactly when `max_hits` removed a hit; the `stop_mask` cut
/// never sets it.
pub fn settle_hits(list: &mut HitList, stop_mask: i32, max_hits: u16) {
    if stop_mask != 0
        && let Some(stop) = list.hits.iter().position(|h| h.contents & stop_mask != 0)
    {
        list.hits.truncate(stop + 1);
    }
    let keep = usize::from(max_hits);
    if list.hits.len() > keep {
        list.hits.truncate(keep);
        list.truncated = true;
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use alloc::vec::Vec;

    const SOLID: i32 = 1;
    const BODY: i32 = 0x0200_0000;

    fn cube(half: f32) -> collision::Bounds {
        collision::Bounds {
            mins: Vec3([-half; 3]),
            maxs: Vec3([half; 3]),
        }
    }

    fn solid(number: i32, owner: i32, x: f32) -> Solid {
        Solid {
            number,
            owner,
            contents: BODY,
            shape: Shape::Box(cube(16.0)),
            origin: [x, 0.0, 0.0],
            angles: [0.0; 3],
        }
    }

    /// A map with no brushes: one split, two empty leaves, the world model.
    fn empty_map() -> Vec<u8> {
        let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
        lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();
        lumps[1].extend_from_slice(&[0u8; 64]);
        lumps[1].extend_from_slice(&0_i32.to_le_bytes());
        lumps[1].extend_from_slice(&1_i32.to_le_bytes());
        for f in [1.0_f32, 0.0, 0.0, 0.0] {
            lumps[2].extend_from_slice(&f.to_le_bytes());
        }
        for v in [0_i32, -1, -2] {
            lumps[3].extend_from_slice(&v.to_le_bytes());
        }
        lumps[3].extend_from_slice(&[0u8; 24]);
        for (cluster, area) in [(0_i32, 0_i32), (1, 1)] {
            lumps[4].extend_from_slice(&cluster.to_le_bytes());
            lumps[4].extend_from_slice(&area.to_le_bytes());
            lumps[4].extend_from_slice(&[0u8; 40]);
        }
        for f in [-4096.0_f32, -4096.0, -4096.0, 4096.0, 4096.0, 4096.0] {
            lumps[7].extend_from_slice(&f.to_le_bytes());
        }
        lumps[7].extend_from_slice(&[0u8; 16]);
        let mut out = Vec::new();
        out.extend_from_slice(b"IBSP");
        out.extend_from_slice(&46_i32.to_le_bytes());
        let mut offset = 8 + 17 * 8;
        for lump in &lumps {
            out.extend_from_slice(&(offset as i32).to_le_bytes());
            out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
            offset += lump.len();
        }
        for lump in &lumps {
            out.extend_from_slice(lump);
        }
        out
    }

    struct World {
        space: Space,
        scratch: Scratch,
        sectors: Sectors,
        found: Found,
        solids: Vec<Solid>,
    }

    impl World {
        fn new(solids: Vec<Solid>) -> Self {
            let mut sectors = Sectors::new(Bounds {
                mins: [-4096.0; 3],
                maxs: [4096.0; 3],
            });
            for (i, s) in solids.iter().enumerate() {
                sectors.file(i as u16, &abs(s));
            }
            let mut space = Space::default();
            let mut scratch = Scratch::default();
            space.load(&empty_map(), &mut scratch).unwrap();
            Self {
                space,
                scratch,
                sectors,
                found: Found::default(),
                solids,
            }
        }

        fn run<R>(&mut self, f: impl FnOnce(&mut Scene, &Sectors, &mut Found) -> R) -> R {
            let solids = self.solids.clone();
            let none = solid(NO_ENTITY, NO_ENTITY, 0.0);
            let solid_of = |n: i32| *solids.get(n as usize).unwrap_or(&none);
            let reach = |n: u16| abs(&solids[usize::from(n)]);
            let trig = |a: f64| (a.sin(), a.cos());
            let mut scene = Scene {
                space: &mut self.space,
                scratch: &mut self.scratch,
                rules: Rules::default(),
                solid: &solid_of,
                reach: &reach,
                records: &[],
                trig: &trig,
                tally: Tally::default(),
            };
            f(&mut scene, &self.sectors, &mut self.found)
        }
    }

    fn abs(s: &Solid) -> Bounds {
        let Shape::Box(b) = s.shape else {
            return Bounds::default();
        };
        Bounds {
            mins: core::array::from_fn(|i| s.origin[i] + b.mins.0[i] - 1.0),
            maxs: core::array::from_fn(|i| s.origin[i] + b.maxs.0[i] + 1.0),
        }
    }

    fn shot(from: f32, to: f32) -> Sweep {
        Sweep {
            start: Vec3([from, 0.0, 0.0]),
            end: Vec3([to, 0.0, 0.0]),
            bounds: collision::Bounds::default(),
            mask: SOLID | BODY,
            capsule: false,
        }
    }

    #[test]
    fn a_miss_reports_no_entity_and_the_nearest_box_wins() {
        let mut w = World::new(alloc::vec![
            solid(0, NO_ENTITY, 200.0),
            solid(1, NO_ENTITY, 100.0)
        ]);
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 50.0), NO_ENTITY).unwrap());
        assert_eq!((t.fraction, t.entity_num), (1.0, NO_ENTITY));
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 400.0), NO_ENTITY).unwrap());
        assert_eq!(t.entity_num, 1);
        assert!((t.end_pos.0[0] - 84.0).abs() < 0.5, "{t:?}");
    }

    #[test]
    fn the_pass_entity_its_missiles_and_its_owners_missiles_are_skipped() {
        // 0 shoots; 1 is its missile; 2 owns 0; 3 is 2's other missile; 4 is
        // a stranger behind them all.
        let mut w = World::new(alloc::vec![
            solid(0, 2, 50.0),
            solid(1, 0, 100.0),
            solid(2, NO_ENTITY, 400.0),
            solid(3, 2, 150.0),
            solid(4, NO_ENTITY, 250.0),
        ]);
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 500.0), 0).unwrap());
        assert_eq!(t.entity_num, 4);
        // Nobody passed: the first box in the way wins.
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 500.0), NO_ENTITY).unwrap());
        assert_eq!(t.entity_num, 0);
    }

    #[test]
    fn an_ownerless_pass_entity_does_not_skip_ownerless_boxes() {
        let mut w = World::new(alloc::vec![
            solid(0, NO_ENTITY, 50.0),
            solid(1, NO_ENTITY, 100.0)
        ]);
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 500.0), 0).unwrap());
        assert_eq!(t.entity_num, 1);
    }

    #[test]
    fn other_contents_are_not_hit() {
        let mut lava = solid(0, NO_ENTITY, 100.0);
        lava.contents = 8;
        let mut w = World::new(alloc::vec![lava]);
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 400.0), NO_ENTITY).unwrap());
        assert_eq!(t.entity_num, NO_ENTITY);
        let t = w.run(|s, _, _| s.contact(shot(0.0, 400.0), 0).unwrap());
        assert_eq!((t.fraction, t.entity_num), (1.0, 0));
    }

    #[test]
    fn starting_inside_a_box_is_kept_while_a_nearer_hit_is_taken() {
        // Starts inside 0, then 1 is nearer than leaving 0 would be... 0 is
        // reported startsolid; the trace keeps that flag.
        let mut w = World::new(alloc::vec![
            solid(0, NO_ENTITY, 0.0),
            solid(1, NO_ENTITY, 100.0)
        ]);
        let t = w.run(|s, sec, f| s.trace(sec, f, shot(0.0, 400.0), NO_ENTITY).unwrap());
        assert!(t.start_solid);
    }

    #[test]
    fn contact_reports_the_entity_only_when_hit() {
        let mut w = World::new(alloc::vec![solid(7, NO_ENTITY, 100.0)]);
        let t = w.run(|s, _, _| s.contact(shot(0.0, 400.0), 0).unwrap());
        assert_eq!(t.entity_num, 7);
        let t = w.run(|s, _, _| s.contact(shot(0.0, 50.0), 0).unwrap());
        assert_eq!((t.fraction, t.entity_num), (1.0, 0));
    }

    #[test]
    fn contents_join_every_box_but_the_pass_entity() {
        // A box reads as body whatever the entity says it is made of (the
        // temporary box's brush is body); the entity's contents are not asked.
        let mut a = solid(0, NO_ENTITY, 0.0);
        a.contents = 8;
        let b = solid(1, NO_ENTITY, 500.0);
        let mut w = World::new(alloc::vec![a, b]);
        let p = Vec3([2.0, 0.0, 0.0]);
        assert_eq!(
            w.run(|s, sec, f| s.contents(sec, f, p, NO_ENTITY).unwrap()),
            BODY
        );
        assert_eq!(w.run(|s, sec, f| s.contents(sec, f, p, 0).unwrap()), 0);
    }

    #[test]
    fn unturned_angles_give_no_axes_and_a_yaw_turns_forward() {
        let mut w = World::new(alloc::vec![]);
        w.run(|s, _, _| {
            assert!(s.axes([0.0, -0.0, 0.0]).is_none());
            assert!(s.axes([f32::NAN, 0.0, 0.0]).is_some());
            let [f, l, u] = s.axes([0.0, 90.0, 0.0]).unwrap();
            assert!(f.0[1] > 0.999 && l.0[0] < -0.999 && u.0[2] > 0.999);
        });
    }

    #[test]
    fn a_bad_inline_model_stops_the_probe() {
        let mut door = solid(0, NO_ENTITY, 100.0);
        door.shape = Shape::Model(5);
        let mut w = World::new(alloc::vec![door]);
        let r = w.run(|s, _, _| s.contact(shot(0.0, 400.0), 0));
        assert_eq!(r, Err(ClipError::BadModel));
    }
}
