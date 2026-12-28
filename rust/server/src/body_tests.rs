//! Acceptance tests for bodies, linking, and hit lists (S2 of
//! the skeletal campaign).
//!
//! Two groups:
//!
//! - **No-body parity.** A seeded fuzz of link, unlink, trace,
//!   capsule trace, clip-to-entity, area query, and point
//!   contents over entities without hit boxes, folded into one
//!   digest of every answer's bits. The golden digest was
//!   recorded from the server before bodies existed (base
//!   `d597103`), so it proves entities without boxes answer bit
//!   for bit as before. It runs before and after the fill.
//! - **Named cases** from the slice issue, against hand-placed
//!   boxes on the `world::tests::map()` fixture. These need the
//!   fill and are ignore-gated until it lands; the executor
//!   removes each `#[ignore]` as it fills the body it needs.
//!
//! Fixture map (see `world::tests::map`): splits at x = 0, 128,
//! 256; x < 0 is solid; a solid wall brush (surface flags 0x10)
//! stands at x 40..56, y and z -64..64; inline model 1 is a
//! brush box x +-16, y +-8, z +-16; the world is x -256..512,
//! y and z -256..256.
use alloc::vec;
use alloc::vec::Vec;

use collision::{Rules, Scratch, Space, Sweep, Vec3};
use game_api::sdk_types::{
    Body, BoxRef, CONTENTS_HITBOX, Hit, HitBox, HitList, MAX_HIT_BOXES, PartId, Quat, TraceQuery,
};
use game_api::{NativeWorld, WorldEntities};

use crate::clip::{NO_ENTITY, WORLD_ENTITY};
use crate::sectors::{Bounds, Found};
use crate::server::Server;
use crate::world::tests::map;
use crate::world::{Collision, SVF_CAPSULE};

const SOLID: i32 = 1;
const PLAYERCLIP: i32 = 0x10000;
const BODY: i32 = 0x0200_0000;
const CORPSE: i32 = 0x0400_0000;
const TRIGGER: i32 = 0x4000_0000;
/// SDK movement mask: solid, player clip, body.
const MOVE_MASK: i32 = SOLID | PLAYERCLIP | BODY;
/// SDK shot mask: solid, body, corpse, hitbox.
const SHOT_MASK: i32 = SOLID | BODY | CORPSE | CONTENTS_HITBOX;
/// A character's entity contents: body, player clip, hitbox.
const CHARACTER: i32 = BODY | PLAYERCLIP | CONTENTS_HITBOX;

const COUNT: usize = 24;

fn trig(angle: f64) -> (f64, f64) {
    (angle.sin(), angle.cos())
}

// ---------------------------------------------------------------
// No-body parity fuzz
// ---------------------------------------------------------------

/// xorshift64*: small, seeded, the same on every host.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// A float in [lo, hi) on a 1/8 grid, so values land on
    /// faces and the epsilon band as often as between them.
    fn grid(&mut self, lo: f32, hi: f32) -> f32 {
        let steps = ((hi - lo) * 8.0) as u64;
        lo + self.below(steps.max(1)) as f32 / 8.0
    }
    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

/// FNV-1a over every word an answer carries.
struct Digest(u64);

impl Digest {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, w: u32) {
        for b in w.to_le_bytes() {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn int(&mut self, v: i32) {
        self.word(v as u32);
    }
    fn float(&mut self, v: f32) {
        self.word(v.to_bits());
    }
    fn vec(&mut self, v: [f32; 3]) {
        v.iter().for_each(|&c| self.float(c));
    }
    fn flag(&mut self, v: bool) {
        self.word(u32::from(v));
    }
    fn trace(&mut self, t: &collision::Trace) {
        self.flag(t.all_solid);
        self.flag(t.start_solid);
        self.float(t.fraction);
        self.vec(t.end_pos.0);
        self.vec(t.plane.normal.0);
        self.float(t.plane.dist);
        self.int(t.surface_flags);
        self.int(t.contents);
        self.int(t.entity_num);
    }
}

const CONTENTS_POOL: [i32; 12] = [
    0,
    SOLID,
    BODY,
    BODY,
    BODY,
    BODY,
    BODY | PLAYERCLIP,
    CORPSE,
    CHARACTER,
    CONTENTS_HITBOX,
    TRIGGER,
    8,
];
const MASK_POOL: [i32; 7] = [
    SOLID,
    SOLID | BODY,
    MOVE_MASK,
    SHOT_MASK,
    CONTENTS_HITBOX,
    BODY | CORPSE,
    -1,
];

/// One random entity without hit boxes: box, capsule, or brush
/// model, any contents, sometimes turned, sometimes outside the
/// world, sometimes owned.
fn scramble(rng: &mut Rng, world: &mut NativeWorld, number: usize) {
    let e = &mut world.entities[number];
    *e = game_api::SharedEntity::default();
    e.set_number(number as i32);
    let brush = rng.chance(10);
    e.bmodel = brush;
    if brush {
        // inline model 1, rarely a model the map lacks
        e.state[40] = abi::Word::from_i32(if rng.chance(5) { 7 } else { 1 });
        e.mins = [-16.0, -8.0, -16.0];
        e.maxs = [16.0, 8.0, 16.0];
    } else {
        e.mins = [
            rng.grid(-40.0, 0.0),
            rng.grid(-40.0, 0.0),
            rng.grid(-40.0, 8.0),
        ];
        e.maxs = [
            rng.grid(0.0, 40.0),
            rng.grid(0.0, 40.0),
            rng.grid(-4.0, 60.0),
        ];
    }
    e.sv_flags = if rng.chance(25) { SVF_CAPSULE } else { 0 };
    e.contents = rng.pick(&CONTENTS_POOL);
    // mostly in the busy middle of the map, sometimes anywhere,
    // outside the world included
    e.origin = if rng.chance(85) {
        [
            rng.grid(-40.0, 440.0),
            rng.grid(-64.0, 64.0),
            rng.grid(-64.0, 64.0),
        ]
    } else {
        [
            rng.grid(-320.0, 560.0),
            rng.grid(-280.0, 280.0),
            rng.grid(-280.0, 280.0),
        ]
    };
    e.angles = if rng.chance(20) {
        [rng.grid(-90.0, 90.0), rng.grid(0.0, 360.0), 0.0]
    } else {
        [0.0; 3]
    };
    e.owner = if rng.chance(30) {
        rng.below(COUNT as u64) as i32
    } else {
        NO_ENTITY
    };
}

fn random_sweep(rng: &mut Rng) -> Sweep {
    let point = rng.chance(50);
    let half = if point {
        [0.0; 3]
    } else {
        [
            rng.grid(0.0, 16.0),
            rng.grid(0.0, 16.0),
            rng.grid(0.0, 24.0),
        ]
    };
    let mut end = || {
        Vec3([
            rng.grid(-100.0, 520.0),
            rng.grid(-80.0, 80.0),
            rng.grid(-80.0, 80.0),
        ])
    };
    let (start, end) = (end(), end());
    Sweep {
        start,
        end,
        bounds: collision::Bounds {
            mins: Vec3(half.map(|h| -h)),
            maxs: Vec3(half),
        },
        mask: rng.pick(&MASK_POOL),
        capsule: rng.chance(15),
    }
}

/// Every answer of a seeded run, folded into one digest. Uses
/// only the server API that existed before bodies, so the same
/// function ran on the base to record the golden.
fn no_body_digest(seed: u64, rounds: usize, queries: usize) -> (u64, Coverage) {
    let mut cover = Coverage::default();
    let mut rng = Rng(seed);
    let mut d = Digest::new();
    let mut space = map();
    let mut server = Server::new();
    server.resize(0, COUNT);
    server.clear_world(&space).unwrap();
    let mut world = NativeWorld::new(COUNT, 0);
    let mut scratch = Scratch::default();
    let mut found = Found::default();

    for _ in 0..rounds {
        // Relink a random subset with fresh fields.
        for number in 0..COUNT {
            if rng.chance(60) {
                scramble(&mut rng, &mut world, number);
            }
            match rng.below(10) {
                0 => server.unlink_entity(&mut world, number),
                1 => {}
                _ => {
                    let report = server.link_entity(&mut world, &space, number);
                    d.flag(report.linked);
                    d.word(report.crowded);
                }
            }
            let e = WorldEntities::entity(&world, number);
            d.flag(e.linked);
            d.int(e.linkcount);
            d.int(e.solid());
            d.vec(e.absmin);
            d.vec(e.absmax);
            let data = &server.entities()[number];
            d.flag(data.linked);
            data.areas.iter().for_each(|&a| d.int(a));
            data.clusters.iter().for_each(|&c| d.int(c));
            d.word(data.cluster_count as u32);
            d.int(data.last_cluster);
        }

        let mut collision = Collision {
            space: &mut space,
            scratch: &mut scratch,
            rules: Rules::default(),
            trig: &trig,
        };
        for _ in 0..queries {
            match rng.below(4) {
                0 | 1 => {
                    let sweep = random_sweep(&mut rng);
                    let pass = if rng.chance(30) {
                        rng.below(COUNT as u64) as i32
                    } else {
                        NO_ENTITY
                    };
                    match server.trace(&world, &mut collision, sweep, pass, &mut found) {
                        Err(_) => {
                            cover.errors += 1;
                            d.word(0xdead_0000);
                        }
                        Ok(p) => {
                            d.trace(&p.value);
                            d.word(p.tally.overflows);
                            let n = p.value.entity_num;
                            if n != NO_ENTITY && n != WORLD_ENTITY {
                                cover.entity_hits += 1;
                                let e = WorldEntities::entity(&world, n as usize);
                                cover.capsule_hits += u32::from(e.sv_flags & SVF_CAPSULE != 0);
                                cover.brush_hits += u32::from(e.bmodel);
                                cover.swept_hits += u32::from(sweep.bounds.maxs.0 != [0.0; 3]);
                            }
                        }
                    }
                }
                2 => {
                    let sweep = random_sweep(&mut rng);
                    let number = rng.below(COUNT as u64 + 2) as i32;
                    match server.clip_to_entity(&world, &mut collision, sweep, number) {
                        Ok(p) => d.trace(&p.value),
                        Err(e) => d.word(0xdead_1000 | error_tag(e)),
                    }
                }
                _ => {
                    let point = Vec3([
                        rng.grid(-100.0, 520.0),
                        rng.grid(-64.0, 64.0),
                        rng.grid(-64.0, 64.0),
                    ]);
                    let pass = rng.below(COUNT as u64 + 1) as i32;
                    match server.point_contents(&world, &mut collision, point, pass, &mut found) {
                        Ok(p) => {
                            d.int(p.value);
                            cover.contents_hits += u32::from(p.value & BODY != 0);
                        }
                        Err(e) => d.word(0xdead_2000 | error_tag(e)),
                    }
                    let lo = [
                        rng.grid(-260.0, 500.0),
                        rng.grid(-260.0, 250.0),
                        rng.grid(-260.0, 250.0),
                    ];
                    let size = rng.grid(0.0, 300.0);
                    let query = Bounds {
                        mins: lo,
                        maxs: lo.map(|c| c + size),
                    };
                    let limit = rng.pick(&[1usize, 3, 8, COUNT]);
                    server.area_entities(&world, &query, limit, &mut found);
                    d.word(found.numbers.len() as u32);
                    found.numbers.iter().for_each(|&n| d.word(u32::from(n)));
                    d.word(found.overflows);
                    cover.area_overflows += u32::from(found.overflows != 0);
                }
            }
        }
    }
    (d.0, cover)
}

/// How much of the space the fuzz reached, so a fuzz that
/// stopped hitting anything fails instead of passing vacuously.
#[derive(Debug, Default)]
struct Coverage {
    entity_hits: u32,
    capsule_hits: u32,
    brush_hits: u32,
    swept_hits: u32,
    contents_hits: u32,
    area_overflows: u32,
    errors: u32,
}

fn error_tag(e: crate::world::WorldError) -> u32 {
    match e {
        crate::world::WorldError::Clip(crate::clip::ClipError::BadModel) => 1,
        crate::world::WorldError::Clip(crate::clip::ClipError::Handle(_)) => 2,
        crate::world::WorldError::Blind(_) => 3,
        crate::world::WorldError::NoWorldModel => 4,
    }
}

/// Recorded from base `d597103`, before bodies existed, with
/// the function above unchanged. A change here is a parity
/// break, never a re-record: entities without hit boxes must
/// answer bit for bit as they did.
const NO_BODY_GOLDEN: [(u64, u64); 3] = [
    (0x5eed_0001, 0xb761_4ff5_6e00_2201),
    (0x5eed_0002, 0x59e8_9101_8d32_5deb),
    (0x0bad_cafe, 0x6820_fcb3_e3eb_ca10),
];

#[test]
fn entities_without_bodies_answer_bit_for_bit_as_before() {
    let mut broken = Vec::new();
    for (seed, golden) in NO_BODY_GOLDEN {
        let (got, cover) = no_body_digest(seed, 32, 64);
        assert!(
            cover.entity_hits >= 20
                && cover.capsule_hits >= 2
                && cover.brush_hits >= 1
                && cover.swept_hits >= 5
                && cover.contents_hits >= 5
                && cover.area_overflows >= 1,
            "seed {seed:#x}: fuzz reaches too little: {cover:?}"
        );
        if got != golden {
            broken.push(alloc::format!(
                "seed {seed:#x}: got {got:#018x}, golden {golden:#018x}"
            ));
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

// ---------------------------------------------------------------
// Named cases (S2 fill)
// ---------------------------------------------------------------
//
// Characters stand in the open part of the map (x 128..512, no
// brushes), are shot along +x from x = 100 unless a case says
// otherwise, and use the SDK convention: entity contents
// CHARACTER, hull_contents PLAYERCLIP, boxes CONTENTS_HITBOX.
// Hull: x and y +-15, z -24..32.

const CHEST: PartId = PartId(1);
const HEAD: PartId = PartId(2);
const ARM: PartId = PartId(3);
const LEAN: PartId = PartId(4);

const HULL_MINS: [f32; 3] = [-15.0, -15.0, -24.0];
const HULL_MAXS: [f32; 3] = [15.0, 15.0, 32.0];
/// `s.solid` of the hull above: x 15, -z 24, z + 32 = 64.
const HULL_SOLID: i32 = (64 << 16) | (24 << 8) | 15;

fn hit_box(center: [f32; 3], half: [f32; 3], part: PartId) -> HitBox {
    HitBox {
        center,
        rotation: Quat::IDENTITY,
        half,
        contents: CONTENTS_HITBOX,
        part,
    }
}

/// A turn of `degrees` about world z, as a unit quaternion.
fn yaw(degrees: f32) -> Quat {
    let half = (f64::from(degrees) * core::f64::consts::PI / 360.0) as f32;
    let (s, c) = trig(f64::from(half));
    Quat([0.0, 0.0, s as f32, c as f32])
}

/// Index 0 chest, index 1 head, both inside the hull.
fn chest() -> HitBox {
    hit_box([0.0, 0.0, 8.0], [6.0, 10.0, 14.0], CHEST)
}
fn head() -> HitBox {
    hit_box([0.0, 0.0, 28.0], [4.0, 4.0, 4.0], HEAD)
}
/// A head leaning out past the hull's +y side: y 36..44, z 20..28.
fn leaning_head() -> HitBox {
    hit_box([0.0, 40.0, 24.0], [4.0, 4.0, 4.0], LEAN)
}

struct Gallery {
    space: Space,
    scratch: Scratch,
    server: Server,
    world: NativeWorld,
    found: Found,
    hits: HitList,
}

impl Gallery {
    fn new() -> Self {
        let space = map();
        let mut server = Server::new();
        server.resize(0, COUNT);
        server.clear_world(&space).unwrap();
        Self {
            space,
            scratch: Scratch::default(),
            server,
            world: NativeWorld::new(COUNT, 0),
            found: Found::default(),
            hits: HitList::default(),
        }
    }

    /// An upright player hull at `origin` with `boxes`, linked.
    fn character(&mut self, n: usize, origin: [f32; 3], boxes: &[HitBox]) {
        self.world.reset_entity(n);
        let e = &mut self.world.entities[n];
        e.set_number(n as i32);
        e.mins = HULL_MINS;
        e.maxs = HULL_MAXS;
        e.contents = CHARACTER;
        e.origin = origin;
        e.owner = NO_ENTITY;
        self.world.bodies[n] = Body {
            hull_contents: PLAYERCLIP,
            boxes: boxes.to_vec(),
        };
        self.link(n);
    }

    /// A body-contents box with no hit boxes (a crate), linked.
    fn crate_at(&mut self, n: usize, origin: [f32; 3]) {
        self.world.reset_entity(n);
        let e = &mut self.world.entities[n];
        e.set_number(n as i32);
        e.mins = [-16.0; 3];
        e.maxs = [16.0; 3];
        e.contents = BODY;
        e.origin = origin;
        e.owner = NO_ENTITY;
        self.link(n);
    }

    fn link(&mut self, n: usize) -> crate::world::LinkReport {
        let report = self.server.link_entity(&mut self.world, &self.space, n);
        assert!(report.linked, "entity {n} must land in the map");
        report
    }

    fn trace(&mut self, sweep: Sweep) -> crate::clip::BoxTrace {
        let mut collision = Collision {
            space: &mut self.space,
            scratch: &mut self.scratch,
            rules: Rules::default(),
            trig: &trig,
        };
        self.server
            .trace_with_box(
                &self.world,
                &mut collision,
                sweep,
                NO_ENTITY,
                &mut self.found,
            )
            .unwrap()
            .value
    }

    fn list(&mut self, query: &TraceQuery) -> Vec<Hit> {
        let mut collision = Collision {
            space: &mut self.space,
            scratch: &mut self.scratch,
            rules: Rules::default(),
            trig: &trig,
        };
        self.server
            .trace_hits(
                &self.world,
                &mut collision,
                query,
                &mut self.found,
                &mut self.hits,
            )
            .unwrap();
        self.hits.hits.clone()
    }
}

fn ray(from: [f32; 3], to: [f32; 3], mask: i32) -> Sweep {
    Sweep {
        start: Vec3(from),
        end: Vec3(to),
        bounds: collision::Bounds::default(),
        mask,
        capsule: false,
    }
}

fn query(from: [f32; 3], to: [f32; 3], mask: i32) -> TraceQuery {
    TraceQuery {
        start: from,
        end: to,
        mins: [0.0; 3],
        maxs: [0.0; 3],
        pass_entity: NO_ENTITY,
        content_mask: mask,
        stop_mask: 0,
        max_hits: TraceQuery::ALL_HITS,
    }
}

/// `(entity, box index)` of each hit, `None` for a whole shape.
fn who(hits: &[Hit]) -> Vec<(i32, Option<u16>)> {
    hits.iter()
        .map(|h| (h.entity, h.hit_box.map(|b| b.index)))
        .collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
#[ignore = "S2 fill"]
fn stacked_targets_list_both_nearest_first() {
    let mut r = Gallery::new();
    r.character(3, [200.0, 0.0, 0.0], &[chest(), head()]);
    r.character(4, [300.0, 0.0, 0.0], &[chest(), head()]);
    let (from, to) = ([100.0, 0.0, 8.0], [500.0, 0.0, 8.0]);

    let t = r.trace(ray(from, to, SHOT_MASK));
    assert_eq!(t.trace.entity_num, 3);
    assert_eq!(
        t.hit_box,
        Some(BoxRef {
            part: CHEST,
            index: 0
        })
    );
    assert!(near(t.trace.fraction, (94.0 - 0.125) / 400.0), "{t:?}");
    assert_eq!(t.trace.contents, CONTENTS_HITBOX);

    let hits = r.list(&query(from, to, SHOT_MASK));
    // hulls are player clip, which the shot mask leaves out
    assert_eq!(who(&hits), vec![(3, Some(0)), (4, Some(0))]);
    assert!(near(hits[1].fraction, (194.0 - 0.125) / 400.0));
    assert_eq!(hits[0].normal, [-1.0, 0.0, 0.0]);
    assert!(!r.hits.truncated);
}

#[test]
#[ignore = "S2 fill"]
fn a_wall_right_behind_a_target_sorts_after_it() {
    let mut r = Gallery::new();
    // chest x 66..78, the wall's face at x 56
    r.character(2, [72.0, 0.0, 0.0], &[chest()]);
    let (from, to) = ([300.0, 0.0, 8.0], [0.0, 0.0, 8.0]);

    let hits = r.list(&query(from, to, SHOT_MASK));
    assert_eq!(who(&hits), vec![(2, Some(0)), (WORLD_ENTITY, None)]);
    assert!(near(hits[0].fraction, (222.0 - 0.125) / 300.0));
    assert!(near(hits[1].fraction, (244.0 - 0.125) / 300.0));
    assert_eq!(hits[1].contents, SOLID);
    assert_eq!(hits[1].surface_flags, 0x10);

    let t = r.trace(ray(from, to, SHOT_MASK));
    assert_eq!(
        (t.trace.entity_num, t.hit_box.map(|b| b.index)),
        (2, Some(0))
    );

    // stopping on the hitbox keeps the target alone
    let mut q = query(from, to, SHOT_MASK);
    q.stop_mask = CONTENTS_HITBOX;
    assert_eq!(who(&r.list(&q)), vec![(2, Some(0))]);
    assert!(!r.hits.truncated);
}

#[test]
#[ignore = "S2 fill"]
fn a_graze_through_the_hull_missing_every_box_hits_nothing() {
    let mut r = Gallery::new();
    r.character(5, [200.0, 0.0, 0.0], &[chest(), head()]);
    // y = 12: inside the hull (+-15), outside the chest (+-10)
    let (from, to) = ([100.0, 12.0, 8.0], [500.0, 12.0, 8.0]);

    let t = r.trace(ray(from, to, SHOT_MASK));
    assert_eq!((t.trace.fraction, t.trace.entity_num), (1.0, NO_ENTITY));
    assert_eq!(t.hit_box, None);
    assert!(r.list(&query(from, to, SHOT_MASK)).is_empty());

    // a mask that includes the hull's contents sees the hull, once
    let hits = r.list(&query(from, to, SHOT_MASK | PLAYERCLIP));
    assert_eq!(who(&hits), vec![(5, None)]);
    assert_eq!(hits[0].contents, PLAYERCLIP);
}

#[test]
#[ignore = "S2 fill"]
fn an_arm_then_the_chest_behind_it_are_both_listed() {
    let mut r = Gallery::new();
    // index 0 chest (x 194..206), index 1 a forearm turned 20
    // degrees, in front of it toward the shooter (x about 184..192)
    let arm = HitBox {
        rotation: yaw(20.0),
        ..hit_box([-12.0, 0.0, 8.0], [3.0, 3.0, 10.0], ARM)
    };
    r.character(6, [200.0, 0.0, 0.0], &[chest(), arm]);
    let (from, to) = ([100.0, 0.0, 8.0], [500.0, 0.0, 8.0]);

    let hits = r.list(&query(from, to, SHOT_MASK));
    // fraction before index: the arm (index 1) comes first
    assert_eq!(who(&hits), vec![(6, Some(1)), (6, Some(0))]);
    assert_eq!(hits[0].hit_box.unwrap().part, ARM);
    assert!(hits[0].fraction < hits[1].fraction);
    // the arm's face is turned, so its normal is not -x
    assert!(hits[0].normal[1].abs() > 0.1, "{:?}", hits[0]);

    let t = r.trace(ray(from, to, SHOT_MASK));
    assert_eq!(
        t.hit_box,
        Some(BoxRef {
            part: ARM,
            index: 1
        })
    );
}

#[test]
#[ignore = "S2 fill"]
fn piercing_lists_every_entity_in_order() {
    let mut r = Gallery::new();
    r.character(7, [200.0, 0.0, 0.0], &[chest()]);
    r.crate_at(8, [300.0, 0.0, 0.0]);
    r.character(9, [400.0, 0.0, 0.0], &[chest()]);
    let hits = r.list(&query([100.0, 0.0, 8.0], [500.0, 0.0, 8.0], SHOT_MASK));
    assert_eq!(who(&hits), vec![(7, Some(0)), (8, None), (9, Some(0))]);
    assert!(hits[1].contents & BODY != 0, "the crate is the stock box");
    assert!(near(hits[1].fraction, (184.0 - 0.125) / 400.0));
    assert!(hits.windows(2).all(|w| w[0].fraction < w[1].fraction));
}

#[test]
#[ignore = "S2 fill"]
fn stop_mask_then_max_hits_and_truncated_only_by_max() {
    let mut r = Gallery::new();
    r.character(7, [200.0, 0.0, 0.0], &[chest()]);
    r.crate_at(8, [300.0, 0.0, 0.0]);
    r.character(9, [400.0, 0.0, 0.0], &[chest()]);
    let base = query([100.0, 0.0, 8.0], [500.0, 0.0, 8.0], SHOT_MASK);
    let run = |r: &mut Gallery, stop: i32, max: u16| {
        let q = TraceQuery {
            stop_mask: stop,
            max_hits: max,
            ..base
        };
        let hits = r.list(&q);
        (who(&hits), r.hits.truncated)
    };
    let (a, c, b) = ((7, Some(0)), (8, None), (9, Some(0)));
    // the stop hit is kept, and a stop cut is not truncation
    assert_eq!(run(&mut r, BODY, TraceQuery::ALL_HITS), (vec![a, c], false));
    assert_eq!(run(&mut r, 0, 2), (vec![a, c], true));
    assert_eq!(run(&mut r, 0, 3), (vec![a, c, b], false));
    assert_eq!(run(&mut r, 0, 0), (vec![], true));
    // stop first, then max
    assert_eq!(run(&mut r, BODY, 2), (vec![a, c], false));
    assert_eq!(run(&mut r, BODY, 1), (vec![a], true));
    // the list is cleared on every call: a miss after a hit is
    // empty and not truncated
    let miss = TraceQuery {
        start: [100.0, 200.0, 8.0],
        end: [500.0, 200.0, 8.0],
        ..base
    };
    r.list(&TraceQuery {
        max_hits: 1,
        ..base
    });
    assert!(r.hits.truncated);
    assert!(r.list(&miss).is_empty());
    assert!(!r.hits.truncated);
}

#[test]
#[ignore = "S2 fill"]
fn a_box_outside_the_hull_is_found_and_hit() {
    let mut r = Gallery::new();
    r.character(10, [200.0, 0.0, 0.0], &[chest(), head(), leaning_head()]);
    let e = WorldEntities::entity(&r.world, 10);
    // union of hull (y up to 15) and the leaning head (y up to 44),
    // one unit wider
    assert_eq!(e.absmin, [184.0, -16.0, -25.0]);
    assert_eq!(e.absmax, [216.0, 45.0, 33.0]);

    // the area query and the trace candidates see the union
    let here = Bounds {
        mins: [198.0, 38.0, 22.0],
        maxs: [202.0, 42.0, 26.0],
    };
    r.server.area_entities(&r.world, &here, COUNT, &mut r.found);
    assert_eq!(r.found.numbers, vec![10]);
    let t = r.trace(ray([100.0, 40.0, 24.0], [500.0, 40.0, 24.0], SHOT_MASK));
    assert_eq!(t.trace.entity_num, 10);
    assert_eq!(
        t.hit_box,
        Some(BoxRef {
            part: LEAN,
            index: 2
        })
    );
}

#[test]
#[ignore = "S2 fill"]
fn hit_boxes_never_block_movement() {
    let mut r = Gallery::new();
    r.character(11, [200.0, 0.0, 0.0], &[chest(), leaning_head()]);
    let mover = |from: [f32; 3], to: [f32; 3]| Sweep {
        bounds: collision::Bounds {
            mins: Vec3(HULL_MINS),
            maxs: Vec3(HULL_MAXS),
        },
        ..ray(from, to, MOVE_MASK)
    };
    // through the leaning head (y 36..44), clear of the hull (y <= 15)
    let t = r.trace(mover([200.0, 100.0, 0.0], [200.0, 40.0, 0.0]));
    assert_eq!((t.trace.fraction, t.trace.entity_num), (1.0, NO_ENTITY));
    let mut q = query([200.0, 100.0, 0.0], [200.0, 40.0, 0.0], MOVE_MASK);
    q.mins = HULL_MINS;
    q.maxs = HULL_MAXS;
    assert!(r.list(&q).is_empty());

    // on into the hull: stopped by it, reported as player clip
    let t = r.trace(mover([200.0, 100.0, 0.0], [200.0, 20.0, 0.0]));
    assert_eq!(t.trace.entity_num, 11);
    assert_eq!(t.hit_box, None);
    assert_eq!(t.trace.contents, PLAYERCLIP);
    assert!(near(t.trace.fraction, (70.0 - 0.125) / 80.0), "{t:?}");
}

#[test]
#[ignore = "S2 fill"]
fn s_solid_encodes_the_hull_not_the_union() {
    let mut r = Gallery::new();
    // an arm raised forward and up, past the hull in the axes
    // `s.solid` encodes (x max 28 > 15, z max 40 > 32): a union
    // would encode (72 << 16) | (24 << 8) | 28
    let raised = hit_box([24.0, 0.0, 36.0], [4.0; 3], ARM);
    r.character(12, [200.0, 0.0, 0.0], &[chest(), raised]);
    let with_boxes = WorldEntities::entity(&r.world, 12);
    r.character(13, [200.0, 100.0, 0.0], &[]);
    let hull_only = WorldEntities::entity(&r.world, 13);
    assert_eq!(hull_only.solid(), HULL_SOLID);
    assert_eq!(with_boxes.solid(), HULL_SOLID);
    // while the abs box is the union
    assert_eq!(with_boxes.absmax, [229.0, 16.0, 41.0]);
    assert_eq!(hull_only.absmax, [216.0, 116.0, 33.0]);
}

#[test]
#[ignore = "S2 fill"]
fn a_reused_entity_number_never_inherits_boxes() {
    let mut r = Gallery::new();
    let n = 14;
    r.character(n, [200.0, 0.0, 0.0], &[chest(), head(), leaning_head()]);
    assert_eq!(r.server.entities()[n].body.boxes.len(), 3);
    let at_chest = ray([100.0, 0.0, 8.0], [500.0, 0.0, 8.0], SHOT_MASK);

    // freed and respawned as a crate, relinked without an unlink:
    // the link replaces the record whole
    r.crate_at(n, [200.0, 0.0, 0.0]);
    assert!(r.server.entities()[n].body.is_empty());
    let t = r.trace(at_chest);
    assert_eq!((t.trace.entity_num, t.hit_box), (n as i32, None));
    assert_eq!(WorldEntities::entity(&r.world, n).absmax[1], 17.0);

    // a game that clears only the body, keeping the entity, also
    // links hull only
    r.character(n, [200.0, 0.0, 0.0], &[chest()]);
    r.world.bodies[n].boxes.clear();
    r.link(n);
    assert!(r.server.entities()[n].body.is_empty());

    // respawned with fewer boxes: the old index 2 is gone
    r.character(n, [200.0, 0.0, 0.0], &[chest(), head(), leaning_head()]);
    r.character(n, [200.0, 0.0, 0.0], &[chest()]);
    assert_eq!(r.server.entities()[n].body.boxes.len(), 1);
    let t = r.trace(ray([100.0, 40.0, 24.0], [500.0, 40.0, 24.0], SHOT_MASK));
    assert_eq!(t.trace.entity_num, NO_ENTITY);

    // unlink, map load, and restart clear the record
    r.character(n, [200.0, 0.0, 0.0], &[chest()]);
    r.server.unlink_entity(&mut r.world, n);
    assert!(r.server.entities()[n].body.is_empty());
    r.character(n, [200.0, 0.0, 0.0], &[chest()]);
    r.server.clear_world(&r.space).unwrap();
    assert!(r.server.entities()[n].body.is_empty());
    r.character(n, [200.0, 0.0, 0.0], &[chest()]);
    r.server.clear_level();
    assert!(r.server.entities()[n].body.is_empty());
}

#[test]
#[ignore = "S2 fill"]
fn a_start_inside_a_box_hits_at_once() {
    let mut r = Gallery::new();
    r.character(15, [200.0, 0.0, 0.0], &[chest()]);
    let t = r.trace(ray([200.0, 0.0, 8.0], [500.0, 0.0, 8.0], SHOT_MASK));
    assert_eq!(t.trace.entity_num, 15);
    assert_eq!(t.trace.fraction, 0.0);
    assert!(t.trace.start_solid);
    assert_eq!(t.hit_box.map(|b| b.index), Some(0));
    assert_eq!(
        t.trace.plane.normal.0,
        [-1.0, 0.0, 0.0],
        "back along the shot"
    );
    let hits = r.list(&query([200.0, 0.0, 8.0], [500.0, 0.0, 8.0], SHOT_MASK));
    assert_eq!(who(&hits), vec![(15, Some(0))]);
    assert!(hits[0].start_solid);
}

#[test]
#[ignore = "S2 fill"]
fn invalid_boxes_are_skipped_and_counted_and_indices_keep() {
    let mut r = Gallery::new();
    let n = 16;
    let nan = hit_box([f32::NAN, 0.0, 0.0], [4.0; 3], HEAD);
    let zero_turn = HitBox {
        rotation: Quat([0.0; 4]),
        ..head()
    };
    let flat = hit_box([0.0; 3], [4.0, 0.0, 4.0], HEAD);
    let inf_turn = HitBox {
        rotation: Quat([f32::INFINITY, 0.0, 0.0, 1.0]),
        ..head()
    };
    let mut boxes = vec![nan, zero_turn, flat, inf_turn, chest()];
    // 40 boxes in all: 8 past the limit are dropped unread
    boxes.resize(40, head());
    r.character(n, [200.0, 0.0, 0.0], &[]);
    r.world.bodies[n].boxes = boxes;
    let report = r.link(n);
    assert_eq!(report.boxes.invalid, 4);
    assert_eq!(report.boxes.dropped, 40 - MAX_HIT_BOXES as u32);
    assert_eq!(r.server.entities()[n].body.boxes.len(), MAX_HIT_BOXES - 4);
    // the chest kept its index in the game's list
    let t = r.trace(ray([100.0, 0.0, 8.0], [500.0, 0.0, 8.0], SHOT_MASK));
    assert_eq!(
        t.hit_box,
        Some(BoxRef {
            part: CHEST,
            index: 4
        })
    );
}

#[test]
#[ignore = "S2 fill"]
fn rotation_is_normalized_and_the_origin_added_once() {
    let mut r = Gallery::new();
    // a long thin box along world y after a 90 degree turn,
    // given as a quaternion three times too long
    let q = yaw(90.0).0.map(|c| c * 3.0);
    let bar = HitBox {
        rotation: Quat(q),
        ..hit_box([0.0, 0.0, 8.0], [20.0, 2.0, 2.0], ARM)
    };
    r.character(17, [200.0, 0.0, 0.0], &[bar]);
    let linked = r.server.entities()[17].body.boxes[0];
    assert_eq!(linked.shape.center.0, [200.0, 0.0, 8.0]);
    assert!((linked.bounds.maxs.0[1] - 20.0).abs() < 1e-4, "{linked:?}");
    assert!((linked.bounds.maxs.0[0] - 202.0).abs() < 1e-4, "{linked:?}");
    // a shot along x at y = 15 crosses the turned bar
    let t = r.trace(ray([100.0, 15.0, 8.0], [500.0, 15.0, 8.0], SHOT_MASK));
    assert_eq!(t.hit_box.map(|b| b.part), Some(ARM));
}

// Pure list rules, on synthetic hits.

fn synthetic(entity: i32, index: Option<u16>, fraction: f32, contents: i32) -> Hit {
    Hit {
        entity,
        hit_box: index.map(|index| BoxRef {
            part: PartId(index),
            index,
        }),
        fraction,
        end: [0.0; 3],
        normal: [0.0; 3],
        contents,
        surface_flags: 0,
        start_solid: false,
    }
}

#[test]
#[ignore = "S2 fill"]
fn hit_order_is_fraction_then_world_first_then_hull_first() {
    let mut list = HitList {
        hits: vec![
            synthetic(3, Some(2), 0.5, CONTENTS_HITBOX),
            synthetic(3, None, 0.5, PLAYERCLIP),
            synthetic(WORLD_ENTITY, None, 0.5, SOLID),
            synthetic(1, Some(0), 0.5, CONTENTS_HITBOX),
            synthetic(3, Some(0), 0.5, CONTENTS_HITBOX),
            synthetic(9, Some(7), 0.25, CONTENTS_HITBOX),
            synthetic(0, None, 0.75, BODY),
        ],
        truncated: false,
    };
    list.hits.sort_unstable_by(crate::clip::hit_order);
    assert_eq!(
        who(&list.hits),
        vec![
            (9, Some(7)),
            (WORLD_ENTITY, None),
            (1, Some(0)),
            (3, None),
            (3, Some(0)),
            (3, Some(2)),
            (0, None),
        ]
    );
}

#[test]
#[ignore = "S2 fill"]
fn settle_hits_cuts_at_the_stop_then_at_max() {
    let sorted = || HitList {
        hits: vec![
            synthetic(1, Some(0), 0.1, CONTENTS_HITBOX),
            synthetic(2, None, 0.2, BODY),
            synthetic(WORLD_ENTITY, None, 0.3, SOLID),
            synthetic(4, Some(1), 0.4, CONTENTS_HITBOX),
        ],
        truncated: false,
    };
    let settled = |stop: i32, max: u16| {
        let mut list = sorted();
        crate::clip::settle_hits(&mut list, stop, max);
        (list.hits.len(), list.truncated)
    };
    assert_eq!(settled(0, TraceQuery::ALL_HITS), (4, false));
    assert_eq!(settled(SOLID, TraceQuery::ALL_HITS), (3, false));
    assert_eq!(settled(CONTENTS_HITBOX, TraceQuery::ALL_HITS), (1, false));
    assert_eq!(settled(SOLID, 3), (3, false));
    assert_eq!(settled(SOLID, 2), (2, true));
    assert_eq!(settled(0, 4), (4, false));
    assert_eq!(settled(0, 0), (0, true));
    assert_eq!(settled(TRIGGER, 5), (4, false));
}

// Link-time pieces, alone.

#[test]
#[ignore = "S2 fill"]
fn box_axes_are_exact_for_identity_and_none_for_bad_quaternions() {
    use crate::link::box_axes;
    let axes = box_axes(Quat::IDENTITY).unwrap();
    assert_eq!(
        axes.map(|a| a.0),
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    );
    // scale does not matter
    assert_eq!(box_axes(Quat([0.0, 0.0, 0.0, 5.0])), Some(axes));
    // a quarter turn about z sends box x to world y
    let turned = box_axes(yaw(90.0)).unwrap();
    assert!((turned[0].0[1] - 1.0).abs() < 1e-6, "{turned:?}");
    assert!((turned[1].0[0] + 1.0).abs() < 1e-6, "{turned:?}");
    for bad in [
        [0.0; 4],
        [f32::NAN, 0.0, 0.0, 1.0],
        [0.0, f32::INFINITY, 0.0, 1.0],
        [0.0, 0.0, 0.0, f32::NEG_INFINITY],
    ] {
        assert_eq!(box_axes(Quat(bad)), None, "{bad:?}");
    }
}

#[test]
#[ignore = "S2 fill"]
fn copy_body_replaces_the_record_and_reuses_its_buffer() {
    use crate::link::{LinkedBody, copy_body};
    let mut record = LinkedBody::default();
    let big = Body {
        hull_contents: PLAYERCLIP,
        boxes: vec![chest(); 20],
    };
    let copied = copy_body(&big, [10.0, 20.0, 30.0], &mut record);
    assert_eq!((copied.invalid, copied.dropped), (0, 0));
    assert_eq!(record.boxes.len(), 20);
    assert_eq!(record.hull_contents, PLAYERCLIP);
    assert_eq!(
        record.boxes[19].reference,
        BoxRef {
            part: CHEST,
            index: 19
        }
    );
    assert_eq!(record.boxes[0].shape.center.0, [10.0, 20.0, 38.0]);
    assert_eq!(record.boxes[0].bounds.mins.0, [4.0, 10.0, 24.0]);
    let capacity = record.boxes.capacity();

    let small = Body {
        hull_contents: 0,
        boxes: vec![head()],
    };
    copy_body(&small, [0.0; 3], &mut record);
    assert_eq!(record.boxes.len(), 1, "replaced, not appended");
    assert_eq!(record.hull_contents, 0);
    assert_eq!(record.boxes.capacity(), capacity);
}

#[test]
#[ignore = "S2 fill"]
fn widen_takes_the_union_one_unit_wider_and_no_boxes_change_nothing() {
    use crate::link::{LinkedBody, copy_body, place, widen};
    let hull = crate::link::Body {
        brush: false,
        contents: CHARACTER,
        mins: HULL_MINS,
        maxs: HULL_MAXS,
        origin: [100.0, 0.0, 0.0],
        angles: [0.0; 3],
    };
    let stock = place(&hull);
    let mut same = stock;
    widen(&mut same, &LinkedBody::default());
    assert_eq!(same, stock);

    let mut record = LinkedBody::default();
    let body = Body {
        hull_contents: PLAYERCLIP,
        boxes: vec![chest(), leaning_head()],
    };
    copy_body(&body, hull.origin, &mut record);
    let mut grown = stock;
    widen(&mut grown, &record);
    assert_eq!(grown.solid, stock.solid);
    assert_eq!(grown.absmin, stock.absmin);
    assert_eq!(grown.absmax, [116.0, 45.0, 33.0]);
}
