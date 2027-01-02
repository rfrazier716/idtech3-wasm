//! `ClientCollision` through the typed client state answers as
//! `server::Scene` does for the same map, shape and placement.

use std::any::Any;

use client::Step;
use collision::{Bounds, Rules, Scratch, Space, Sweep, Trace, Vec3 as ClipVec3};
use contracts::{ClipTrace, Collider, GameFault, SessionCtx};
use engine::client::services::{FrameArgs, NoInput, NoTransport, RetainedServices};
use engine::client::{ClientState, ClipWorld};
use server::{Found, Scene, Sectors, Shape, Solid, Tally};

/// Stock `ENTITYNUM_NONE`.
const NONE: i32 = 1023;
const SOLID: i32 = 1;
const BODY: i32 = 0x0200_0000;
const HULL: ([f32; 3], [f32; 3]) = ([-15.0, -15.0, -24.0], [15.0, 15.0, 32.0]);

fn trig(x: f64) -> (f64, f64) {
    x.sin_cos()
}

/// Services that lend a collision world, or none.
struct Maps {
    space: Option<Space>,
    scratch: Scratch,
}

impl RetainedServices for Maps {
    fn render_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn audio_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn ui_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn console_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn cinematic_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn voice_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn avi_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn native_clip(&mut self) -> Option<ClipWorld<'_>> {
        Some(ClipWorld {
            space: self.space.as_mut()?,
            scratch: &mut self.scratch,
            trig,
        })
    }
}

fn client(space: Option<Space>) -> ClientState {
    ClientState::new(
        client::ClientCore::new(client::ClientSettings::default()),
        Box::new(NoTransport),
        Box::new(Maps {
            space,
            scratch: Scratch::default(),
        }),
        Box::new(NoInput),
    )
}

/// A wall at x 100..132 (the world) and inline model 1, a
/// 48 x 16 x 32 slab: one node, two leaves, two box brushes.
fn map() -> Space {
    let mut lumps: [Vec<u8>; 17] = Default::default();
    let put = |lump: &mut Vec<u8>, words: &[i32]| {
        lump.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    };
    let float = |v: f32| v.to_bits() as i32;
    // One solid shader: a 64-byte name, surface flags, contents.
    lumps[1].extend([0u8; 64]);
    put(&mut lumps[1], &[0, SOLID]);
    // Plane 0 splits far to the left of everything.
    put(&mut lumps[2], &[float(1.0), 0, 0, float(-1000.0)]);
    let brushes: [([f32; 3], [f32; 3]); 2] = [
        ([100.0, -64.0, -64.0], [132.0, 64.0, 64.0]),
        ([-24.0, -8.0, -16.0], [24.0, 8.0, 16.0]),
    ];
    for (b, (mins, maxs)) in brushes.iter().enumerate() {
        for axis in 0..3 {
            for (sign, dist) in [(-1.0, -mins[axis]), (1.0, maxs[axis])] {
                let mut plane = [0, 0, 0, float(dist)];
                plane[axis] = float(sign);
                let number = (lumps[2].len() / 16) as i32;
                put(&mut lumps[2], &plane);
                put(&mut lumps[9], &[number, 0]);
            }
        }
        put(&mut lumps[8], &[b as i32 * 6, 6, 0]);
    }
    // Node: plane, children (leaves 0 and 1), bounds.
    put(&mut lumps[3], &[0, -1, -2, 0, 0, 0, 0, 0, 0]);
    // Leaves: cluster, area, bounds, surfaces, brushes.
    put(&mut lumps[4], &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    put(&mut lumps[4], &[0; 12]);
    put(&mut lumps[6], &[0]);
    // Models: bounds, surfaces, brushes.
    let bounds = [([-512.0; 3], [512.0; 3]), brushes[1]];
    for (b, (mins, maxs)) in bounds.into_iter().enumerate() {
        let corners: Vec<i32> = mins.into_iter().chain(maxs).map(float).collect();
        put(&mut lumps[7], &corners);
        put(&mut lumps[7], &[0, 0, b as i32, 1]);
    }

    let mut bsp = b"IBSP".to_vec();
    put(&mut bsp, &[46]);
    let mut offset = 8 + 17 * 8;
    for lump in &lumps {
        put(&mut bsp, &[offset, lump.len() as i32]);
        offset += lump.len() as i32;
    }
    bsp.extend(lumps.concat());
    let mut space = Space::new();
    space
        .load(&bsp, &mut Scratch::default())
        .expect("synthetic map loads");
    space
}

/// What `server::Scene` answers: for one entity of that shape, or
/// for the world with no entities.
fn server_sweep(space: &mut Space, sweep: Sweep, solid: Option<Solid>) -> Trace {
    let mut scratch = Scratch::default();
    let solid_of = |_| {
        solid.unwrap_or(Solid {
            shape: Shape::Model(0),
            origin: [0.0; 3],
            angles: [0.0; 3],
            contents: 0,
            owner: NONE,
            number: 0,
        })
    };
    let reach = |_| server::Bounds::default();
    let mut scene = Scene {
        space,
        scratch: &mut scratch,
        rules: Rules::default(),
        solid: &solid_of,
        reach: &reach,
        trig: &trig,
        tally: Tally::default(),
    };
    match solid {
        Some(_) => scene.contact(sweep, 0),
        None => scene.trace(&Sectors::default(), &mut Found::default(), sweep, NONE),
    }
    .expect("server sweep")
}

/// Each shape a client can name, with the entity the server would
/// hold for it.
fn shapes() -> Vec<(Collider, Option<Solid>)> {
    let solid = |shape, origin, angles| {
        Some(Solid {
            shape,
            origin,
            angles,
            contents: SOLID | BODY,
            owner: NONE,
            number: 0,
        })
    };
    let origin = [0.0, 200.0, 0.0];
    let mut shapes = vec![(Collider::World, None)];
    for angles in [[0.0; 3], [10.0, 30.0, 5.0]] {
        shapes.push((
            Collider::InlineModel {
                index: 1,
                origin,
                angles,
            },
            solid(Shape::Model(1), origin, angles),
        ));
    }
    let (mins, maxs) = HULL;
    shapes.push((
        Collider::Box { mins, maxs, origin },
        solid(
            Shape::Box(Bounds {
                mins: ClipVec3(mins),
                maxs: ClipVec3(maxs),
            }),
            origin,
            [0.0; 3],
        ),
    ));
    shapes
}

#[test]
fn every_shape_answers_as_the_server_does() {
    let mut space = map();
    let mut native = client(Some(map()));
    let mut hits = 0;
    for step in -6..=6 {
        let offset = step as f32 * 7.25;
        for (collider, solid) in shapes() {
            let (start, end) = match collider {
                Collider::World => ([0.0, offset, 0.0], [300.0, offset, 3.0]),
                _ => ([-200.0, 200.0 + offset, 0.0], [200.0, 200.0 - offset, 3.0]),
            };
            for capsule in [false, true] {
                let request = ClipTrace {
                    start,
                    end,
                    mins: HULL.0,
                    maxs: HULL.1,
                    content_mask: SOLID | BODY,
                    capsule,
                };
                let client = SessionCtx::new(&mut native)
                    .collision()
                    .trace(&request, &collider)
                    .expect("client sweep");
                let sweep = Sweep {
                    start: ClipVec3(start),
                    end: ClipVec3(end),
                    bounds: Bounds {
                        mins: ClipVec3(HULL.0),
                        maxs: ClipVec3(HULL.1),
                    },
                    mask: SOLID | BODY,
                    capsule,
                };
                let server = server_sweep(&mut space, sweep, solid);
                assert_eq!(client.fraction.to_bits(), server.fraction.to_bits());
                assert_eq!(client.end_pos, server.end_pos.0);
                assert_eq!(client.plane.normal, server.plane.normal.0);
                assert_eq!(client.plane.dist, server.plane.dist);
                assert_eq!(client.start_solid, server.start_solid);
                assert_eq!(client.all_solid, server.all_solid);
                assert_eq!(client.contents, server.contents);
                hits += i32::from(client.fraction < 1.0);
            }
        }
    }
    assert!(hits > 40, "the sweeps must actually hit things: {hits}");
}

#[test]
fn no_map_is_empty_space_and_a_bad_model_is_a_drop() {
    let request = ClipTrace {
        start: [0.0; 3],
        end: [1.0, 2.0, 3.0],
        mins: [0.0; 3],
        maxs: [0.0; 3],
        content_mask: SOLID,
        capsule: false,
    };
    let mut empty = client(None);
    let mut session = SessionCtx::new(&mut empty);
    let queries = session.collision();
    let clear = queries.trace(&request, &Collider::World).expect("no map");
    assert_eq!((clear.fraction, clear.end_pos), (1.0, request.end));
    assert_eq!(queries.point_contents([0.0; 3], &Collider::World), Ok(0));
    assert_eq!(queries.inline_model_count(), 0);

    let mut loaded = client(Some(map()));
    let mut session = SessionCtx::new(&mut loaded);
    let missing = Collider::InlineModel {
        index: 2,
        origin: [0.0; 3],
        angles: [0.0; 3],
    };
    assert!(matches!(
        session.collision().trace(&request, &missing),
        Err(GameFault::Drop(_))
    ));
}
