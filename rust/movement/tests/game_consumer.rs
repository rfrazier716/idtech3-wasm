//! Plays the game consumer: a server-side `client_think`-shaped step
//! that copies its character into a `KinematicBody`, runs the
//! primitives with a trace closure over `contracts::World::trace`, and
//! copies the result back. The world is a fake that implements the real
//! `World` trait, so the closure shape is the one a native server game
//! writes. Sweep-based acceptance cases live here because they need a
//! world to hit.

use contracts::{
    Entity, EntityNum, GameFault, Plane, PlayerWords, Seat, TraceRequest, TraceResult, Vec3, World,
};
use movement::{
    AccelMode, Friction, GroundFriction, GroundParams, GroundState, KinematicBody, MoveAxes,
    SliceLimits, SlideParams, SlideReport, StepParams, Sweep,
};

/// Stock contents bits the fake world and the game agree on.
const CONTENTS_SOLID: i32 = 1;
const CONTENTS_WATER: i32 = 32;
const MASK_PLAYERSOLID: i32 = CONTENTS_SOLID | 0x10000 | 0x2000000;

/// A solid in the fake world: a convex brush as planes (outward
/// normals, `normal · p <= dist` inside), owned by entity `entity_num`
/// (the stock world number for map geometry).
#[derive(Clone, Debug)]
struct Brush {
    planes: Vec<Plane>,
    contents: i32,
    entity_num: i32,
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
        let _ = (mins, maxs);
        todo!("fill: six axial planes, CONTENTS_SOLID, world entity number")
    }

    /// Axis-aligned box of `contents` owned by `entity_num`.
    fn add_entity_box(&mut self, mins: Vec3, maxs: Vec3, contents: i32, entity_num: i32) {
        let _ = (mins, maxs, contents, entity_num);
        todo!("fill: like add_box with owner and contents")
    }

    /// Half-space solid below the plane through `point` with unit
    /// `normal` (a floor, slope or wall), bounded by a large box.
    fn add_half_space(&mut self, point: Vec3, normal: Vec3) {
        let _ = (point, normal);
        todo!("fill: one sloped plane plus bounding axial planes")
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
        let _ = request;
        todo!("fill: log, fail_at, box-vs-brush sweep with expanded planes, first hit")
    }
    fn point_contents(&mut self, point: Vec3, pass_entity: i32) -> Result<i32, GameFault> {
        let _ = (point, pass_entity);
        todo!("fill: OR of contents of brushes containing point")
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
#[derive(Clone, Copy, Debug)]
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
/// consumer has none. Fill: the loop, with `GroundFriction { friction:
/// 6.0, stop_speed: 100.0 }`, ground accel 10 / air accel 1 in
/// `AccelMode::StrafeJump`, speed 320, gravity `[0, 0, -800]`.
fn think(
    world: &mut dyn World,
    who: &mut Character,
    cmd: &contracts::UserCmd,
) -> Result<Vec<SlideReport>, GameFault> {
    let _ = (world, who, cmd);
    todo!("fill: the consumer loop, using tracer() and consumer_shape()")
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
#[ignore = "fill: slide_move"]
fn wall_slide_preserves_tangential_velocity() {
    // Wall plane x = 100 (normal -x). Body at x 50 on no ground, no
    // gravity, velocity [400, 300, 0], dt 0.5: after slide_move the hull
    // face (origin x + maxs x) is within 0.25 of x 100 and not past it,
    // y advanced by the unblocked remainder of the move, x velocity is the
    // overclipped residual (|vx| < 1, moving away), vy is still 300, and
    // the report is clipped with impact_speed 400 and touched [1022].
    let _ = (
        FakeWorld::default(),
        character_at([50.0, 0.0, 0.0]),
        SlideParams::STOCK,
    );
    todo!()
}

#[test]
#[ignore = "fill: slide_move"]
fn crease_corner_stops_without_tunneling() {
    // Two walls meeting at an acute 60-degree corner, body driven into
    // the corner at 600 units/s for 1 s: the body ends inside the free
    // space (a point_contents and an all-solid probe at its origin are
    // clear), the final velocity has no component into either wall, and
    // three-plane contact (add a floor) zeroes velocity entirely.
    todo!()
}

#[test]
#[ignore = "fill: slide_move"]
fn slide_integrates_gravity_and_clips_to_ground() {
    // Airborne body, gravity [0, 0, -800], dt 0.05, starting vz 0, no
    // hits: end velocity z is -40 and the move used the average -20 for
    // the displacement (origin z drops by 1.0). On a ground plane with
    // on_ground set, starting velocity into the plane is clipped first.
    todo!()
}

#[test]
#[ignore = "fill: step_slide_move"]
fn step_up_onto_ledge_within_step_height() {
    // Floor at z 0 (body standing on it, walking), a ledge box 16 high
    // ahead at x 64: walking into it at 320 for 0.2 s with STOCK params
    // ends with the body on top of the ledge (origin z rose by 16 within
    // tolerance), step_delta 16, and x progress past the ledge face.
    todo!()
}

#[test]
#[ignore = "fill: step_slide_move"]
fn step_refused_above_step_height() {
    // Same, ledge 24 high (> 18): the body stays at floor height,
    // stops at the ledge face, step_delta 0, clipped true.
    todo!()
}

#[test]
#[ignore = "fill: step_slide_move"]
fn lookahead_refuses_step_while_rising() {
    // Moving up (vz 200) next to a 16 high ledge with no floor under the
    // start (airborne over a pit): STOCK lookahead keeps the plain
    // slide, step_delta 0; with lookahead off the same input steps.
    todo!()
}

#[test]
#[ignore = "fill: step_slide_move"]
fn phantom_lift_guard_keeps_plain_slide_on_degenerate_stair() {
    // A 16 high sliver 2 units deep with a drop behind it (no floor at
    // the stepped position), body walking into it: phantom_lift on keeps
    // the plain slide (step_delta 0, z unchanged); STOCK (off) takes the
    // stepped result as stock id Tech 3 does.
    todo!()
}

#[test]
#[ignore = "fill: step_slide_move"]
fn arbitrary_up_normal_steps_along_wall_walk_orientation() {
    // The ledge scenario rotated so the floor is the wall x = 0 (normal
    // +x) and up_normal is [1, 0, 0]: the body walks along +z into a
    // ledge 16 thick and ends with origin x risen by 16, step_delta 16.
    // The same scene, numbers and outcome as the upright case, rotated.
    todo!()
}

#[test]
#[ignore = "fill: ground_trace"]
fn ground_detection_walkable_vs_steep() {
    // Body resting 0.1 above a 30-degree slope (normal z 0.866 >= 0.7):
    // on_ground and walking, plane_normal is the slope normal,
    // entity_num 1022. On a 50-degree slope (normal z 0.643 < 0.7):
    // on_ground true, walking false. 1 unit above flat floor: AIRBORNE.
    todo!()
}

#[test]
#[ignore = "fill: ground_trace"]
fn ground_reports_entity_and_surface() {
    // Standing on an entity box owned by entity 37: entity_num 37 and
    // that brush's surface flags come back; movement does nothing else
    // with them.
    todo!()
}

#[test]
#[ignore = "fill: ground_trace, correct_all_solid"]
fn all_solid_recovery_moves_to_free_jitter() {
    // Body origin 0.5 inside a wall face (all solid at the origin, free
    // at origin + [-1, 0, 0]): ground_trace moves origin to the first
    // free jitter in fixed order and classifies ground from there. Fully
    // embedded (all 27 probes solid): AIRBORNE and origin unchanged.
    todo!()
}

#[test]
#[ignore = "fill: think"]
fn touched_entities_reported_not_acted_on() {
    // Walking into an entity box owned by entity 12, then a second owned
    // by 13: the reports' touched() lists 12 and 13 (and 1022 for the
    // floor if hit), each once; the fake world's entity store was never
    // written (every World mutator is unreachable!).
    todo!()
}

#[test]
#[ignore = "fill: think"]
fn trace_error_propagates_and_leaves_body_unchanged() {
    // fail_at Some(2): slide_move, step_slide_move and ground_trace each
    // return Err(GameFault::Drop(..)) from the third trace, and the
    // KinematicBody passed in is bit-identical to before the call.
    todo!()
}

#[test]
#[ignore = "fill: think"]
fn consumer_think_runs_a_command_end_to_end() {
    // Character on flat floor, usercmd forward 127 at server_time 150
    // from command_time 0: think runs three slices (66, 66, 18), ends
    // walking with x velocity toward 320, command_time 150, and two runs
    // from the same start give bit-identical characters (determinism).
    let _ = character_at;
    todo!()
}

#[test]
#[ignore = "fill: think"]
fn consumer_samples_water_through_point_contents() {
    // A water brush up to z 10 around the character (origin z 0, stock
    // probe from hull mins -24 and view height 26): water_level 2 after
    // think, contents CONTENTS_WATER, sampled through
    // World::point_contents with the character's pass entity.
    todo!()
}
