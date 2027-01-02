//! Plays the game consumer: a server-side `client_think`-shaped step
//! that copies its character into a `KinematicBody`, runs the
//! primitives with a trace closure over `contracts::World::trace`, and
//! copies the result back. The world is a fake that implements the real
//! `World` trait, so the closure shape is the one a native server game
//! writes. Sweep-based acceptance cases live here because they need a
//! world to hit.

use contracts::{
    Entity, EntityNum, GameFault, HitEntity, Plane, PlayerWords, Seat, TraceRequest, TraceResult,
    Vec3, World,
};
use movement::{
    AccelMode, Friction, GroundFriction, GroundParams, GroundState, KinematicBody, MoveAxes,
    SliceLimits, SlideParams, SlideReport, StepParams, Sweep,
};

/// Stock contents bits the fake world and the game agree on.
const CONTENTS_SOLID: i32 = 1;
const CONTENTS_WATER: i32 = 32;
const MASK_PLAYERSOLID: i32 = CONTENTS_SOLID | 0x10000 | 0x2000000;
const WORLD_NUM: i32 = 1022; // EntityNum::WORLD

/// A solid in the fake world: a convex brush as planes (outward
/// normals, `normal · p <= dist` inside), owned by entity `entity_num`
/// (the stock world number for map geometry).
#[derive(Clone, Debug)]
struct Brush {
    planes: Vec<Plane>,
    contents: i32,
    entity_num: i32,
    surface_flags: i32,
}

fn plane(normal: Vec3, dist: f32) -> Plane {
    let mut kind = 3u8;
    let mut signbits = 0u8;
    for (i, component) in normal.iter().enumerate() {
        if *component < 0.0 {
            signbits |= 1 << i;
        }
        if component.abs() == 1.0 {
            kind = i as u8;
        }
    }
    Plane {
        normal,
        dist,
        kind,
        signbits,
    }
}

fn box_planes(mins: Vec3, maxs: Vec3) -> Vec<Plane> {
    vec![
        plane([1.0, 0.0, 0.0], maxs[0]),
        plane([-1.0, 0.0, 0.0], -mins[0]),
        plane([0.0, 1.0, 0.0], maxs[1]),
        plane([0.0, -1.0, 0.0], -mins[1]),
        plane([0.0, 0.0, 1.0], maxs[2]),
        plane([0.0, 0.0, -1.0], -mins[2]),
    ]
}

/// The fake world: brushes, swept by expanding each plane by the hull
/// (stock box-brush sweep), and a trace log so tests can count probes.
#[derive(Default)]
struct FakeWorld {
    brushes: Vec<Brush>,
    traces: Vec<TraceRequest>,
    /// When set, the Nth trace (0-based) fails, to prove `Err`
    /// propagates and leaves the body untouched.
    fail_at: Option<usize>,
}

impl FakeWorld {
    /// Axis-aligned solid box owned by the world.
    fn add_box(&mut self, mins: Vec3, maxs: Vec3) {
        self.add_entity_box(mins, maxs, CONTENTS_SOLID, WORLD_NUM);
    }

    /// Axis-aligned box of `contents` owned by `entity_num`.
    fn add_entity_box(&mut self, mins: Vec3, maxs: Vec3, contents: i32, entity_num: i32) {
        self.brushes.push(Brush {
            planes: box_planes(mins, maxs),
            contents,
            entity_num,
            surface_flags: 0,
        });
    }

    /// Half-space solid below the plane through `point` with unit
    /// `normal` (a floor, slope or wall), bounded by a large box.
    fn add_half_space(&mut self, point: Vec3, normal: Vec3) {
        let mut planes = vec![plane(normal, movement::math::dot(normal, point))];
        planes.extend(box_planes([-4096.0; 3], [4096.0; 3]));
        self.brushes.push(Brush {
            planes,
            contents: CONTENTS_SOLID,
            entity_num: WORLD_NUM,
            surface_flags: 0,
        });
    }

    fn add_floor(&mut self) {
        self.add_box([-500.0, -500.0, -100.0], [500.0, 500.0, 0.0]);
    }
}

impl World for FakeWorld {
    fn set_entity_count(&mut self, _count: u32) -> Result<(), GameFault> {
        unreachable!("movement never calls set_entity_count")
    }
    fn set_entity(&mut self, _num: EntityNum, _entity: &Entity) -> Result<(), GameFault> {
        unreachable!("movement never calls set_entity")
    }
    fn set_player(&mut self, _seat: Seat, _state: &PlayerWords) -> Result<(), GameFault> {
        unreachable!("movement never calls set_player")
    }
    fn link(&mut self, _num: EntityNum) -> Result<(), GameFault> {
        unreachable!("movement never calls link")
    }
    fn unlink(&mut self, _num: EntityNum) -> Result<(), GameFault> {
        unreachable!("movement never calls unlink")
    }
    fn set_brush_model(
        &mut self,
        _num: EntityNum,
        _name: &[u8],
    ) -> Result<(Vec3, Vec3), GameFault> {
        unreachable!("movement never calls set_brush_model")
    }
    fn entities_in_box(&mut self, _mins: Vec3, _maxs: Vec3, _limit: usize) -> Vec<EntityNum> {
        unreachable!("movement never calls entities_in_box")
    }
    fn trace(&mut self, request: &TraceRequest) -> Result<TraceResult, GameFault> {
        self.traces.push(*request);
        if self.fail_at == Some(self.traces.len() - 1) {
            return Err(GameFault::Drop("fake trace failure".to_string()));
        }
        // Swept box against convex brushes: expand each plane by the
        // hull's support in the plane direction, then clip the origin
        // segment against the expanded polyhedron (Cyrus-Beck). The
        // first hit by fraction wins; ties keep brush order.
        let dir = movement::math::sub(request.end, request.start);
        let mut best: Option<TraceResult> = None;
        for brush in &self.brushes {
            if brush.entity_num == request.pass_entity {
                continue;
            }
            if brush.contents & request.content_mask == 0 {
                continue;
            }
            let mut expanded = Vec::with_capacity(brush.planes.len());
            for p in &brush.planes {
                let mut min_dot = 0.0;
                for i in 0..3 {
                    min_dot += if p.normal[i] >= 0.0 {
                        p.normal[i] * request.mins[i]
                    } else {
                        p.normal[i] * request.maxs[i]
                    };
                }
                expanded.push((p, p.dist - min_dot));
            }
            let dist_at =
                |point: Vec3, p: &Plane, dist: f32| movement::math::dot(p.normal, point) - dist;
            // Resting contact (distance 0) is not inside; embedded is.
            let start_inside = expanded
                .iter()
                .all(|(p, dist)| dist_at(request.start, p, *dist) < -1e-4);
            let candidate = if start_inside {
                let end_inside = expanded
                    .iter()
                    .all(|(p, dist)| dist_at(request.end, p, *dist) < -1e-4);
                let closest = expanded
                    .iter()
                    .max_by(|a, b| {
                        dist_at(request.start, a.0, a.1)
                            .partial_cmp(&dist_at(request.start, b.0, b.1))
                            .unwrap()
                    })
                    .unwrap()
                    .0;
                TraceResult {
                    all_solid: end_inside,
                    start_solid: true,
                    fraction: 0.0,
                    end_pos: request.start,
                    plane: *closest,
                    surface_flags: brush.surface_flags,
                    contents: brush.contents,
                    entity: HitEntity::from_word(brush.entity_num),
                }
            } else {
                let mut enter = 0.0f32;
                let mut exit = 1.0f32;
                let mut enter_plane: Option<Plane> = None;
                let mut ok = true;
                for (p, dist) in &expanded {
                    let d0 = dist_at(request.start, p, *dist);
                    let denom = movement::math::dot(p.normal, dir);
                    if denom == 0.0 {
                        if d0 > 0.0 {
                            ok = false;
                            break;
                        }
                        continue;
                    }
                    let t = -d0 / denom;
                    if denom < 0.0 {
                        // >= so resting contact (t == 0, moving into
                        // the plane) is a hit at fraction 0.
                        if t >= enter {
                            enter = t;
                            enter_plane = Some(**p);
                        }
                    } else if t < exit {
                        exit = t;
                    }
                }
                if !ok || enter > exit || enter >= 1.0 || exit <= 0.0 {
                    continue;
                }
                let Some(hit_plane) = enter_plane else {
                    continue;
                };
                TraceResult {
                    all_solid: false,
                    start_solid: false,
                    fraction: enter,
                    end_pos: movement::math::ma(request.start, enter, dir),
                    plane: hit_plane,
                    surface_flags: brush.surface_flags,
                    contents: brush.contents,
                    entity: HitEntity::from_word(brush.entity_num),
                }
            };
            if best
                .as_ref()
                .is_none_or(|b| candidate.fraction < b.fraction)
            {
                best = Some(candidate);
            }
        }
        Ok(best.unwrap_or(TraceResult {
            all_solid: false,
            start_solid: false,
            fraction: 1.0,
            end_pos: request.end,
            plane: Plane::default(),
            surface_flags: 0,
            contents: 0,
            entity: HitEntity::None,
        }))
    }
    fn point_contents(&mut self, point: Vec3, pass_entity: i32) -> Result<i32, GameFault> {
        let mut contents = 0;
        for brush in &self.brushes {
            if brush.entity_num == pass_entity {
                continue;
            }
            if brush
                .planes
                .iter()
                .all(|p| movement::math::dot(p.normal, point) <= p.dist + 1e-4)
            {
                contents |= brush.contents;
            }
        }
        Ok(contents)
    }
    fn entity_contact(
        &mut self,
        _mins: Vec3,
        _maxs: Vec3,
        _num: EntityNum,
        _capsule: bool,
    ) -> Result<bool, GameFault> {
        unreachable!("movement never calls entity_contact")
    }
    fn in_pvs(&mut self, _a: Vec3, _b: Vec3, _ignore_portals: bool) -> Result<bool, GameFault> {
        unreachable!("movement never calls in_pvs")
    }
    fn set_area_portal(&mut self, _num: EntityNum, _open: bool) -> Result<(), GameFault> {
        unreachable!("movement never calls set_area_portal")
    }
    fn areas_connected(&mut self, _a: i32, _b: i32) -> bool {
        unreachable!("movement never calls areas_connected")
    }
    fn map_entities(&self) -> &[u8] {
        unreachable!("movement never calls map_entities")
    }
}

/// The game's character record: what a native server game keeps per
/// seat. Movement sees only the `KinematicBody` and `GroundState`
/// copied out of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Character {
    entity_num: i32,
    body: KinematicBody,
    ground: GroundState,
    command_time: i32,
    delta_angles: [i32; 3],
    view: Vec3,
    water_level: u8,
}

const UP: Vec3 = [0.0, 0.0, 1.0];
const HULL_MINS: Vec3 = [-15.0, -15.0, -24.0];
const HULL_MAXS: Vec3 = [15.0, 15.0, 32.0];

fn character_at(origin: Vec3) -> Character {
    Character {
        entity_num: 0,
        body: KinematicBody {
            origin,
            velocity: [0.0; 3],
            mins: HULL_MINS,
            maxs: HULL_MAXS,
            up_normal: UP,
        },
        ground: GroundState::AIRBORNE,
        command_time: 0,
        delta_angles: [0; 3],
        view: [0.0; 3],
        water_level: 0,
    }
}

fn walking_ground() -> GroundState {
    GroundState {
        on_ground: true,
        walking: true,
        plane_normal: UP,
        entity: HitEntity::World,
        surface_flags: 0,
    }
}

/// The game's trace closure over the host world: its pass entity, its
/// mask, box sweeps. This is the consumer shape the crate promises.
fn tracer<'w>(
    world: &'w mut dyn World,
    pass_entity: i32,
) -> impl FnMut(Sweep) -> Result<TraceResult, GameFault> + 'w {
    move |sweep: Sweep| world.trace(&sweep.request(pass_entity, MASK_PLAYERSOLID, false))
}

/// One `client_think`-shaped step: slice the command, and per slice
/// view angles, ground, friction, accelerate, step slide, ground, water.
/// Jump and stance policy would sit between ground and friction; this
/// consumer has none.
fn think(
    world: &mut dyn World,
    who: &mut Character,
    cmd: &contracts::UserCmd,
) -> Result<Vec<SlideReport>, GameFault> {
    let mut reports = Vec::new();
    let slices: Vec<_> =
        movement::slice_command_time(who.command_time, cmd.server_time, SliceLimits::STOCK)
            .collect();
    for slice in slices {
        let dt = slice.msec as f32 / 1000.0;
        who.view = movement::update_view_angles(cmd.angles, &mut who.delta_angles, 16000);
        let pass = who.entity_num;
        let report = {
            let mut trace = tracer(world, pass);
            who.ground = movement::ground_trace(&mut who.body, &GroundParams::STOCK, &mut trace)?;
            let mut axes = MoveAxes::from_usercmd(cmd);
            if who.ground.walking {
                axes.up = 0;
            }
            let scale = movement::cmd_scale(axes, 320.0);
            let yaw = who.view[1] * core::f32::consts::PI / 180.0;
            let forward = [yaw.cos(), yaw.sin(), 0.0];
            let right = [yaw.sin(), -yaw.cos(), 0.0];
            let wish_vec = movement::math::add(
                movement::math::add(
                    movement::math::scale(forward, axes.forward as f32 * scale),
                    movement::math::scale(right, axes.right as f32 * scale),
                ),
                [0.0, 0.0, axes.up as f32 * scale],
            );
            let (wish_dir, wish_speed) = movement::math::normalize(wish_vec);
            let friction = Friction {
                ground: if who.ground.walking {
                    Some(GroundFriction {
                        friction: 6.0,
                        stop_speed: 100.0,
                    })
                } else {
                    None
                },
                water: who.water_level as f32,
                flight: 0.0,
            };
            who.body.velocity = movement::apply_friction(
                who.body.velocity,
                dt,
                &friction,
                if who.ground.walking { Some(UP) } else { None },
            );
            who.body.velocity = movement::accelerate(
                who.body.velocity,
                wish_dir,
                wish_speed,
                if who.ground.walking { 10.0 } else { 1.0 },
                dt,
                AccelMode::StrafeJump,
            );
            let report = movement::step_slide_move(
                &mut who.body,
                &who.ground,
                [0.0, 0.0, -800.0],
                dt,
                &StepParams::STOCK,
                &mut trace,
            )?;
            who.ground = movement::ground_trace(&mut who.body, &GroundParams::STOCK, &mut trace)?;
            report
        };
        let probe = movement::WaterProbe::stock(who.body.mins[2], 26.0);
        let water = movement::sample_water_level(
            who.body.origin,
            who.body.up_normal,
            &probe,
            CONTENTS_WATER,
            &mut |point| world.point_contents(point, pass),
        )?;
        who.water_level = water.level;
        who.command_time = slice.end_time;
        reports.push(report);
    }
    Ok(reports)
}

/// Compile-time proof of the consumer shape, not run: every sweeping
/// primitive takes the game's `World::trace` closure with
/// `E = GameFault` and propagates its fault with `?`, and fluid
/// sampling takes `World::point_contents` the same way. The fill's
/// `think` is this, in loop order.
#[allow(dead_code)]
fn consumer_shape(
    world: &mut dyn World,
    who: &mut Character,
    cmd: &contracts::UserCmd,
) -> Result<(), GameFault> {
    let dt = 0.008;
    for slice in movement::slice_command_time(who.command_time, cmd.server_time, SliceLimits::STOCK)
    {
        who.view = movement::update_view_angles(cmd.angles, &mut who.delta_angles, 16000);
        let axes = MoveAxes::from_usercmd(cmd);
        let wish_speed = movement::cmd_scale(axes, 320.0) * 127.0;
        let pass = who.entity_num;
        {
            let mut trace = tracer(world, pass);
            who.ground = movement::ground_trace(&mut who.body, &GroundParams::STOCK, &mut trace)?;
            let friction = Friction {
                ground: Some(GroundFriction {
                    friction: 6.0,
                    stop_speed: 100.0,
                }),
                ..Friction::default()
            };
            who.body.velocity =
                movement::apply_friction(who.body.velocity, dt, &friction, Some(UP));
            who.body.velocity = movement::accelerate(
                who.body.velocity,
                [1.0, 0.0, 0.0],
                wish_speed,
                10.0,
                dt,
                AccelMode::StrafeJump,
            );
            let _report: SlideReport = movement::step_slide_move(
                &mut who.body,
                &who.ground,
                [0.0, 0.0, -800.0],
                dt,
                &StepParams::STOCK,
                &mut trace,
            )?;
            let _plain: SlideReport = movement::slide_move(
                &mut who.body,
                &who.ground,
                [0.0; 3],
                dt,
                &SlideParams::STOCK,
                &mut trace,
            )?;
            let _free: Option<Vec3> = movement::correct_all_solid(&who.body, &mut trace)?;
        }
        let probe = movement::WaterProbe::stock(who.body.mins[2], 26.0);
        let water = movement::sample_water_level(
            who.body.origin,
            who.body.up_normal,
            &probe,
            CONTENTS_WATER,
            &mut |point| world.point_contents(point, pass),
        )?;
        who.water_level = water.level;
        who.command_time = slice.end_time;
    }
    Ok(())
}

#[test]
fn wall_slide_preserves_tangential_velocity() {
    let mut world = FakeWorld::default();
    world.add_box([100.0, -500.0, -500.0], [200.0, 500.0, 500.0]);
    let mut who = character_at([50.0, 0.0, 0.0]);
    who.body.velocity = [400.0, 300.0, 0.0];
    let report = movement::slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0; 3],
        0.5,
        &SlideParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    let face = who.body.origin[0] + who.body.maxs[0];
    assert!(face <= 100.0 && face > 99.75, "hull face at {face}");
    assert!(
        (who.body.origin[1] - 150.0).abs() < 0.1,
        "{:?}",
        who.body.origin
    );
    assert!(who.body.velocity[0].abs() < 1.0 && who.body.velocity[0] < 0.0);
    assert_eq!(who.body.velocity[1], 300.0);
    assert!(report.clipped && !report.stuck);
    assert!((report.impact_speed - 400.0).abs() < 1e-3);
    assert_eq!(report.touched(), &[HitEntity::World]);
}

#[test]
fn crease_corner_stops_without_tunneling() {
    // Two walls meeting at an acute corner: x = 100 and a second wall
    // whose outward normal is 60 degrees off the first.
    let n_a = [-1.0, 0.0, 0.0];
    let n_b = [-0.5, -0.8660254, 0.0];
    let mut world = FakeWorld::default();
    world.add_half_space([100.0, 0.0, 0.0], n_a);
    world.add_half_space([100.0, 0.0, 0.0], n_b);
    let mut who = character_at([0.0, 0.0, 0.0]);
    who.body.velocity = [563.8, 205.2, 0.0]; // 600 units/s into the corner
    movement::slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0; 3],
        1.0,
        &SlideParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        who.body.origin[0] < 100.0,
        "no tunneling: {:?}",
        who.body.origin
    );
    assert_eq!(
        world.point_contents(who.body.origin, 0).unwrap() & CONTENTS_SOLID,
        0,
        "origin in free space"
    );
    assert!(movement::math::dot(who.body.velocity, n_a) >= -0.01);
    assert!(movement::math::dot(who.body.velocity, n_b) >= -0.01);

    // Add a floor: three-plane contact zeroes velocity entirely.
    world.add_half_space([0.0, 0.0, -24.0], UP);
    let mut who = character_at([0.0, 0.0, 0.0]);
    who.body.velocity = [563.8, 205.2, 0.0];
    movement::slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0; 3],
        1.0,
        &SlideParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        movement::math::length(who.body.velocity) < 1.0,
        "three planes stop the body: {:?}",
        who.body.velocity
    );
    assert!(who.body.origin[0] < 100.0);
}

#[test]
fn slide_integrates_gravity_and_clips_to_ground() {
    let mut world = FakeWorld::default();
    let mut who = character_at([0.0, 0.0, 100.0]);
    movement::slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0, 0.0, -800.0],
        0.05,
        &SlideParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!((who.body.velocity[2] - -40.0).abs() < 1e-4);
    assert!(
        (who.body.origin[2] - 99.0).abs() < 1e-4,
        "average-velocity drop"
    );

    // On ground, starting velocity into the plane is clipped first:
    // the body does not sink through the floor it stands on.
    world.add_floor();
    let mut who = character_at([0.0, 0.0, 24.0]);
    who.body.velocity = [100.0, 0.0, -100.0];
    movement::slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0, 0.0, -800.0],
        0.05,
        &SlideParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(who.body.origin[2] >= 24.0, "{:?}", who.body.origin);
    assert!((who.body.origin[0] - 5.0).abs() < 0.01);
    assert!(who.body.velocity[2] >= 0.0 && who.body.velocity[2] < 1.0);
    assert_eq!(who.body.velocity[0], 100.0);
}

fn ledge_world(height: f32) -> FakeWorld {
    let mut world = FakeWorld::default();
    world.add_floor();
    world.add_box([64.0, -500.0, 0.0], [500.0, 500.0, height]);
    world
}

#[test]
fn step_up_onto_ledge_within_step_height() {
    let mut world = ledge_world(16.0);
    let mut who = character_at([0.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 0.0];
    let report = movement::step_slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0, 0.0, -800.0],
        0.2,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        (who.body.origin[2] - 40.0).abs() < 0.1,
        "{:?}",
        who.body.origin
    );
    assert!((report.step_delta - 16.0).abs() < 0.1);
    assert!(
        who.body.origin[0] > 49.0,
        "past the ledge face: {:?}",
        who.body.origin
    );
}

#[test]
fn step_refused_above_step_height() {
    let mut world = ledge_world(24.0);
    let mut who = character_at([0.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 0.0];
    let report = movement::step_slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0, 0.0, -800.0],
        0.2,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        (who.body.origin[2] - 24.0).abs() < 0.1,
        "{:?}",
        who.body.origin
    );
    assert!(
        who.body.origin[0] <= 49.1,
        "stopped at the face: {:?}",
        who.body.origin
    );
    assert_eq!(report.step_delta, 0.0);
    assert!(report.clipped);
}

#[test]
fn lookahead_refuses_step_while_rising() {
    // A ledge with no floor under the start, close enough that the
    // rising body clips its face before clearing it: rising past it
    // is a jump, not a step.
    let mut world = FakeWorld::default();
    world.add_box([64.0, -500.0, 0.0], [500.0, 500.0, 16.0]);
    let mut who = character_at([40.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 200.0];
    let report = movement::step_slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0; 3],
        0.2,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert_eq!(report.step_delta, 0.0);
    assert!(
        who.body.origin[0] <= 49.1,
        "plain slide kept: {:?}",
        who.body.origin
    );

    let mut who = character_at([40.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 200.0];
    let no_lookahead = StepParams {
        lookahead: false,
        ..StepParams::STOCK
    };
    let report = movement::step_slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0; 3],
        0.2,
        &no_lookahead,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        report.step_delta > 0.0,
        "same input steps without lookahead"
    );
    assert!(who.body.origin[0] > 49.0);
}

#[test]
fn phantom_lift_guard_keeps_plain_slide_on_degenerate_stair() {
    // A 16-high sliver with a pit behind it: the stepped slide clears
    // the sliver and its down sweep finds no floor. The guard keeps
    // the plain slide; with the guard off the stepped result is kept.
    let build = || {
        let mut world = FakeWorld::default();
        world.add_box([-500.0, -500.0, -100.0], [64.0, 500.0, 0.0]); // floor ends at the sliver
        world.add_box([64.0, -500.0, 0.0], [66.0, 500.0, 16.0]); // sliver
        world
    };
    let mut world = build();
    let mut who = character_at([0.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 0.0];
    let guarded = StepParams {
        phantom_lift: true,
        ..StepParams::STOCK
    };
    let report = movement::step_slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0, 0.0, -800.0],
        0.3,
        &guarded,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert_eq!(report.step_delta, 0.0);
    assert!(
        (who.body.origin[2] - 24.0).abs() < 0.1,
        "{:?}",
        who.body.origin
    );
    assert!(who.body.origin[0] <= 49.1);

    let mut world = build();
    let mut who = character_at([0.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 0.0];
    let report = movement::step_slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0, 0.0, -800.0],
        0.3,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        report.step_delta > 0.0,
        "guard off takes the stepped result"
    );
    assert!(who.body.origin[0] > 49.0);
}

#[test]
fn step_pushes_down_only_by_height_actually_climbed() {
    // Low ceiling caps the climb at 5 of the 18 step height. Past a
    // 4-high sliver the floor drops 10; pushing down the full
    // step_height would land the body 10 below its start without
    // falling. Pushing down only the climbed 5 leaves it at the
    // climbed height, still above the start.
    let mut world = FakeWorld::default();
    world.add_box([-500.0, -500.0, -100.0], [64.0, 500.0, 0.0]); // start floor
    world.add_box([64.0, -500.0, -100.0], [66.0, 500.0, 4.0]); // sliver
    world.add_box([66.0, -500.0, -100.0], [500.0, 500.0, -10.0]); // dropped floor
    world.add_box([-500.0, -500.0, 61.0], [500.0, 500.0, 200.0]); // ceiling
    let mut who = character_at([0.0, 0.0, 24.0]);
    who.body.velocity = [320.0, 0.0, 0.0];
    let report = movement::step_slide_move(
        &mut who.body,
        &walking_ground(),
        [0.0; 3],
        0.3,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        who.body.origin[0] > 49.0,
        "past the sliver: {:?}",
        who.body.origin
    );
    assert!(
        who.body.origin[2] >= 24.0,
        "never pushed below the start height: {:?}",
        who.body.origin
    );
    assert!(
        (who.body.origin[2] - 29.0).abs() < 0.1,
        "down sweep is the climbed 5, finding no floor: {:?}",
        who.body.origin
    );
    assert!((report.step_delta - 5.0).abs() < 0.1);
}

#[test]
fn arbitrary_up_normal_steps_along_wall_walk_orientation() {
    // The ledge scenario rotated: the floor is the wall x = 0 with
    // normal +x, up is +x, and the body walks along +z into a ledge
    // 16 thick. It ends risen 16 along +x, step_delta 16.
    let mut world = FakeWorld::default();
    world.add_box([-100.0, -500.0, -500.0], [0.0, 500.0, 500.0]); // wall floor
    world.add_box([0.0, -500.0, 64.0], [16.0, 500.0, 500.0]); // ledge
    let mut who = character_at([15.0, 0.0, 0.0]);
    who.body.up_normal = [1.0, 0.0, 0.0];
    who.body.velocity = [0.0, 0.0, 320.0];
    let ground = GroundState {
        plane_normal: [1.0, 0.0, 0.0],
        ..walking_ground()
    };
    let report = movement::step_slide_move(
        &mut who.body,
        &ground,
        [-800.0, 0.0, 0.0],
        0.2,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(
        (who.body.origin[0] - 31.0).abs() < 0.1,
        "{:?}",
        who.body.origin
    );
    assert!((report.step_delta - 16.0).abs() < 0.1);
    assert!(
        who.body.origin[2] > 32.0,
        "past the ledge face: {:?}",
        who.body.origin
    );
}

#[test]
fn ground_detection_walkable_vs_steep() {
    // 30-degree slope: normal z 0.866 >= 0.7, walkable.
    let mut world = FakeWorld::default();
    world.add_half_space([0.0, 0.0, 0.0], [-0.5, 0.0, 0.8660254]);
    let mut who = character_at([0.0, 0.0, 32.75]);
    let ground = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(ground.on_ground && ground.walking, "{ground:?}");
    assert!((ground.plane_normal[2] - 0.8660254).abs() < 1e-5);
    assert_eq!(ground.entity, HitEntity::World);

    // 50-degree slope: normal z 0.643 < 0.7, ground but not walkable.
    let mut world = FakeWorld::default();
    world.add_half_space([0.0, 0.0, 0.0], [-0.7660444, 0.0, 0.6427876]);
    let mut who = character_at([0.0, 0.0, 41.97]);
    let ground = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(ground.on_ground && !ground.walking, "{ground:?}");

    // One unit above flat floor: the 0.25 probe finds nothing.
    let mut world = FakeWorld::default();
    world.add_floor();
    let mut who = character_at([0.0, 0.0, 25.0]);
    let ground = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert_eq!(ground, GroundState::AIRBORNE);
}

#[test]
fn ground_reports_entity_and_surface() {
    let mut world = FakeWorld::default();
    world.add_entity_box(
        [-500.0, -500.0, -100.0],
        [500.0, 500.0, 0.0],
        CONTENTS_SOLID,
        37,
    );
    world.brushes[0].surface_flags = 0x1234;
    let mut who = character_at([0.0, 0.0, 24.1]);
    let ground = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert!(ground.on_ground && ground.walking);
    assert_eq!(ground.entity, HitEntity::Entity(37));
    assert_eq!(ground.surface_flags, 0x1234);
}

#[test]
fn all_solid_recovery_moves_to_free_jitter() {
    // Hull face 0.5 inside the wall x = 0, one unit above the floor:
    // the first free jitter in fixed order is origin + [-1, -1, -1],
    // and ground classifies from there.
    let mut world = FakeWorld::default();
    world.add_floor();
    world.add_box([0.0, -500.0, -500.0], [100.0, 500.0, 500.0]);
    let mut who = character_at([-14.5, 0.0, 25.0]);
    let ground = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert_eq!(who.body.origin, [-15.5, -1.0, 24.0]);
    assert!(ground.on_ground && ground.walking, "{ground:?}");

    // Fully embedded: all 27 probes solid, airborne, origin unchanged.
    let mut world = FakeWorld::default();
    world.add_box([-100.0; 3], [100.0; 3]);
    let mut who = character_at([0.0, 0.0, 0.0]);
    let ground = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    )
    .unwrap();
    assert_eq!(ground, GroundState::AIRBORNE);
    assert_eq!(who.body.origin, [0.0, 0.0, 0.0]);
}

#[test]
fn touched_entities_reported_not_acted_on() {
    // Step onto entity 12's ledge, then walk into entity 13's wall.
    // The reports name both (and the world floor); every World mutator
    // in the fake is unreachable!, so nothing was acted on.
    let mut world = FakeWorld::default();
    world.add_floor();
    world.add_entity_box(
        [64.0, -500.0, 0.0],
        [500.0, 500.0, 16.0],
        CONTENTS_SOLID,
        12,
    );
    world.add_entity_box(
        [160.0, -500.0, 16.0],
        [176.0, 500.0, 200.0],
        CONTENTS_SOLID,
        13,
    );
    let mut who = character_at([0.0, 0.0, 24.0]);
    let cmd = contracts::UserCmd {
        server_time: 800,
        angles: [0; 3],
        buttons: 0,
        weapon: 0,
        forward: 127,
        right: 0,
        up: 0,
    };
    let reports = think(&mut world, &mut who, &cmd).unwrap();
    let mut touched: Vec<HitEntity> = Vec::new();
    for report in &reports {
        for &entity in report.touched() {
            if !touched.contains(&entity) {
                touched.push(entity);
            }
        }
    }
    assert!(
        touched.contains(&HitEntity::Entity(12)),
        "touched {touched:?}"
    );
    assert!(
        touched.contains(&HitEntity::Entity(13)),
        "touched {touched:?}"
    );
    assert!(
        who.body.origin[0] <= 145.1,
        "stopped at entity 13: {:?}",
        who.body.origin
    );
}

#[test]
fn trace_error_propagates_and_leaves_body_unchanged() {
    // slide_move: two wall bumps (x, then y; the upward component
    // keeps the body moving), then the completing sweep is the third
    // trace and it fails.
    let build = || {
        let mut world = FakeWorld::default();
        world.add_box([100.0, -500.0, -500.0], [200.0, 500.0, 500.0]);
        world.add_box([-500.0, 100.0, -500.0], [500.0, 200.0, 500.0]);
        world.fail_at = Some(2);
        world
    };
    let mut world = build();
    let mut who = character_at([50.0, 50.0, 24.0]);
    who.body.velocity = [400.0, 300.0, 100.0];
    let before = who.body;
    let result = movement::slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0; 3],
        0.5,
        &SlideParams::STOCK,
        &mut tracer(&mut world, 0),
    );
    assert!(matches!(result, Err(GameFault::Drop(_))));
    assert_eq!(who.body, before);

    // step_slide_move: the failure lands inside the plain slide.
    let mut world = build();
    let mut who = character_at([50.0, 50.0, 24.0]);
    who.body.velocity = [400.0, 300.0, 100.0];
    let before = who.body;
    let result = movement::step_slide_move(
        &mut who.body,
        &GroundState::AIRBORNE,
        [0.0; 3],
        0.5,
        &StepParams::STOCK,
        &mut tracer(&mut world, 0),
    );
    assert!(matches!(result, Err(GameFault::Drop(_))));
    assert_eq!(who.body, before);

    // ground_trace: probe is all solid, the third trace is a jitter
    // probe inside correct_all_solid.
    let mut world = FakeWorld::default();
    world.add_box([-100.0; 3], [100.0; 3]);
    world.fail_at = Some(2);
    let mut who = character_at([0.0, 0.0, 0.0]);
    let before = who.body;
    let result = movement::ground_trace(
        &mut who.body,
        &GroundParams::STOCK,
        &mut tracer(&mut world, 0),
    );
    assert!(matches!(result, Err(GameFault::Drop(_))));
    assert_eq!(who.body, before);
}

#[test]
fn consumer_think_runs_a_command_end_to_end() {
    let run = || {
        let mut world = FakeWorld::default();
        world.add_floor();
        let mut who = character_at([0.0, 0.0, 24.0]);
        let cmd = contracts::UserCmd {
            server_time: 150,
            angles: [0; 3],
            buttons: 0,
            weapon: 0,
            forward: 127,
            right: 0,
            up: 0,
        };
        let reports = think(&mut world, &mut who, &cmd).unwrap();
        (who, reports)
    };
    let (who, reports) = run();
    assert_eq!(reports.len(), 3, "slices 66, 66, 18");
    assert_eq!(who.command_time, 150);
    assert!(who.ground.walking, "{:?}", who.ground);
    assert!(
        who.body.velocity[0] > 150.0 && who.body.velocity[0] <= 320.0,
        "accelerating toward 320: {:?}",
        who.body.velocity
    );
    assert!(who.body.origin[0] > 0.0);
    assert!((who.body.origin[2] - 24.0).abs() < 0.1);
    // Determinism: the same start gives a bit-identical character.
    let (again, again_reports) = run();
    assert_eq!(who, again);
    assert_eq!(reports, again_reports);
}

#[test]
fn consumer_samples_water_through_point_contents() {
    let mut world = FakeWorld::default();
    world.add_floor();
    world.add_entity_box(
        [-500.0, -500.0, -100.0],
        [500.0, 500.0, 30.0],
        CONTENTS_WATER,
        900,
    );
    let mut who = character_at([0.0, 0.0, 24.0]);
    let cmd = contracts::UserCmd {
        server_time: 66,
        angles: [0; 3],
        buttons: 0,
        weapon: 0,
        forward: 0,
        right: 0,
        up: 0,
    };
    think(&mut world, &mut who, &cmd).unwrap();
    assert_eq!(who.water_level, 2, "feet and waist wet, head dry");
    // The same sample directly, through World::point_contents with the
    // character's pass entity.
    let probe = movement::WaterProbe::stock(HULL_MINS[2], 26.0);
    let sample =
        movement::sample_water_level(who.body.origin, UP, &probe, CONTENTS_WATER, &mut |point| {
            world.point_contents(point, who.entity_num)
        })
        .unwrap();
    assert_eq!(sample.level, 2);
    assert_ne!(sample.contents & CONTENTS_WATER, 0);
}
