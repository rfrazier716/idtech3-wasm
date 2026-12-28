//! Linking and tracing allocate nothing once buffers have grown (S2 exit
//! gate), counted per thread as `collision/tests/zero_alloc.rs` counts.
//!
//! Each test warms up by running its whole motion cycle once, so every
//! sector list, record buffer, `Found`, and `HitList` has reached its size,
//! then runs the same cycle again under the counter.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use collision::{Bounds as Extents, Rules, Scratch, Space, Sweep, Vec3};
use game_api::{Body, CONTENTS_HITBOX, HitBox, HitList, PartId, Quat, TraceQuery};
use game_api::{NativeWorld, WorldEntities};
use server::{Bounds, Collision, Found, NO_ENTITY, Server};

struct CountingAlloc;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.set(ALLOCS.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.set(ALLOCS.get() + 1);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn allocations_in(f: impl FnOnce()) -> usize {
    let before = ALLOCS.get();
    f();
    ALLOCS.get() - before
}

const SOLID: i32 = 1;
const PLAYERCLIP: i32 = 0x10000;
const BODY: i32 = 0x0200_0000;
const SHOT_MASK: i32 = SOLID | BODY | CONTENTS_HITBOX;
const COUNT: usize = 16;
const BOXES: usize = 17;

/// A map with no brushes: one split at x = 0, two empty leaves, the world
/// model +-4096 (as in the `clip` tests).
fn empty_map() -> Space {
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
    let mut space = Space::default();
    space.load(&out, &mut Scratch::default()).unwrap();
    space
}

fn trig(angle: f64) -> (f64, f64) {
    (angle.sin(), angle.cos())
}

struct Arena {
    space: Space,
    scratch: Scratch,
    server: Server,
    world: NativeWorld,
    found: Found,
    hits: HitList,
}

impl Arena {
    /// `COUNT` upright hulls in a row along x; with `boxes`, each carries
    /// `BOXES` hit boxes as an SDK character does.
    fn new(boxes: bool) -> Self {
        let space = empty_map();
        let mut server = Server::new();
        server.resize(0, COUNT);
        server.clear_world(&space).unwrap();
        let mut world = NativeWorld::new(COUNT, 0);
        for n in 0..COUNT {
            let e = &mut world.entities[n];
            e.set_number(n as i32);
            e.mins = [-15.0, -15.0, -24.0];
            e.maxs = [15.0, 15.0, 32.0];
            e.contents = if boxes {
                BODY | PLAYERCLIP | CONTENTS_HITBOX
            } else {
                BODY
            };
            e.owner = NO_ENTITY;
            if boxes {
                world.bodies[n] = Body {
                    hull_contents: PLAYERCLIP,
                    boxes: (0..BOXES)
                        .map(|i| HitBox {
                            center: [0.0, 0.0, -20.0 + 3.0 * i as f32],
                            rotation: Quat::IDENTITY,
                            half: [6.0, 6.0, 2.0],
                            contents: CONTENTS_HITBOX,
                            part: PartId(i as u16),
                        })
                        .collect(),
                };
            }
        }
        Self {
            space,
            scratch: Scratch::default(),
            server,
            world,
            found: Found::default(),
            hits: HitList::default(),
        }
    }

    /// One server frame of step `t`: every entity moves and, with boxes,
    /// re-poses them in place (the game's buffer is edited, not rebuilt),
    /// then is relinked.
    fn relink(&mut self, t: usize) {
        for n in 0..COUNT {
            let x = 64.0 * n as f32 + 8.0 * (t % 4) as f32;
            self.world.entities[n].origin = [x, 0.0, 0.0];
            let lean = (t % 4) as f32;
            for b in &mut self.world.bodies[n].boxes {
                b.center[1] = lean;
                b.rotation = Quat([0.0, 0.0, 0.1 * lean, 1.0]);
            }
            self.server.link_entity(&mut self.world, &self.space, n);
        }
    }

    /// Shots and an area query across the row.
    fn probe(&mut self, t: usize, lists: bool) {
        let mut collision = Collision {
            space: &mut self.space,
            scratch: &mut self.scratch,
            rules: Rules::default(),
            trig: &trig,
        };
        let z = -16.0 + 4.0 * (t % 8) as f32;
        let sweep = Sweep {
            start: Vec3([-100.0, 0.0, z]),
            end: Vec3([1200.0, 0.0, z]),
            bounds: Extents::default(),
            mask: SHOT_MASK,
            capsule: false,
        };
        let traced = self
            .server
            .trace(
                &self.world,
                &mut collision,
                sweep,
                NO_ENTITY,
                &mut self.found,
            )
            .unwrap();
        assert!(traced.value.fraction < 1.0);
        if lists {
            let query = TraceQuery {
                start: sweep.start.0,
                end: sweep.end.0,
                mins: [0.0; 3],
                maxs: [0.0; 3],
                pass_entity: NO_ENTITY,
                content_mask: SHOT_MASK,
                stop_mask: 0,
                max_hits: TraceQuery::ALL_HITS,
            };
            self.server
                .trace_hits(
                    &self.world,
                    &mut collision,
                    &query,
                    &mut self.found,
                    &mut self.hits,
                )
                .unwrap();
            assert!(!self.hits.hits.is_empty());
        }
        let whole = Bounds {
            mins: [-200.0; 3],
            maxs: [1200.0, 200.0, 200.0],
        };
        self.server
            .area_entities(&self.world, &whole, COUNT, &mut self.found);
        assert_eq!(self.found.numbers.len(), COUNT);
        assert!(WorldEntities::entity(&self.world, 0).linked);
    }
}

#[test]
fn relinking_without_bodies_allocates_nothing() {
    let mut a = Arena::new(false);
    (0..4).for_each(|t| a.relink(t));
    let n = allocations_in(|| (0..8).for_each(|t| a.relink(t)));
    assert_eq!(n, 0);
}

#[test]
#[ignore = "Sectors::find allocates its walk stack per call (sectors.rs), pre-existing; S2 fill"]
fn tracing_without_bodies_allocates_nothing() {
    let mut a = Arena::new(false);
    (0..8).for_each(|t| {
        a.relink(t);
        a.probe(t, false);
    });
    let n = allocations_in(|| {
        (0..16).for_each(|t| {
            a.relink(t);
            a.probe(t, false);
        })
    });
    assert_eq!(n, 0);
}

#[test]
#[ignore = "S2 fill"]
fn linking_and_tracing_bodies_allocate_nothing_once_grown() {
    let mut a = Arena::new(true);
    (0..8).for_each(|t| {
        a.relink(t);
        a.probe(t, true);
    });
    let n = allocations_in(|| {
        (0..16).for_each(|t| {
            a.relink(t);
            a.probe(t, true);
        })
    });
    assert_eq!(n, 0);
}
