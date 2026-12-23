//! Entity clipping: what a server trace or contents probe hits among the
//! world and the linked entities (the game's `trap_Trace`,
//! `trap_TraceCapsule`, `trap_PointContents`, and the bots' traces).
//!
//! A probe asks the world first, then every entity the sector index files
//! near the probe, each through its own collision shape: the inline model of
//! a brush entity (turned by its angles), or a temporary box or capsule built
//! from its bounds. Entities are read when the probe reaches them, through a
//! closure, so the game's array stays the only copy of their state.
use collision::{Effort, HandleError, Pose, Rules, Scratch, Space, Sweep, Trace, Vec3};

use crate::sectors::{Bounds, Found, Sectors};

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
    /// `(sin, cos)` of an angle in radians, the platform's.
    pub trig: &'a dyn Fn(f64) -> (f64, f64),
    pub tally: Tally,
}

impl Scene<'_> {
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
        let world = self.space.sweep(0, sweep, self.rules, self.scratch)?;
        self.space.record_outcome(&world);
        self.tally.add(world.effort);
        let mut best = world.trace;
        best.entity_num = if best.fraction != 1.0 {
            WORLD_ENTITY
        } else {
            NO_ENTITY
        };
        if best.fraction == 0.0 {
            return Ok(best); // blocked at once by the world
        }

        // Everything the whole move could touch, one unit wider on each side
        // (moves stop an epsilon short of a surface).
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
        self.nearby(sectors, &reach, found);

        // Without a pass entity nothing is skipped; an ownerless one skips
        // entities owned by -1 (none in practice, but the rule is the stock one).
        let skip = (pass != NO_ENTITY).then(|| {
            let owner = (self.solid)(pass).owner;
            if owner == NO_ENTITY { -1 } else { owner }
        });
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
            let mut hit = self.sweep_against(sweep, &solid)?;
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
            }
        }
        Ok(best)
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
