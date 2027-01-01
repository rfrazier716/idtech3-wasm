//! Plays the game consumer end to end.
//!
//! Server side: a fake `contracts::World` hands over `STOCK_LUMP`; the
//! test game walks it, applies its own spawn policy (a classname match
//! table and a gametype filter that live in this test, as they would
//! in a game), builds a `TargetIndex`, spawns doors, a plat, a train on
//! its corners, a bobber, a pendulum and a jump pad aimed with
//! `aim_at_apex`, and ticks them: each tick evaluates every team with
//! `MoverDelta::from_trajectories`, pushes through its own `PushWorld`
//! over its dense entity array, applies its own blocking policy (door
//! reverses, bobber crushes), steps movers and writes `MoverUpdate`s
//! into its replicated state.
//!
//! Client side: decodes the replicated trajectories, predicts a player
//! riding the plat with `mover_rider_delta` (pre-move pivot,
//! `apply_combined`) and agrees with where the server put them.
//!
//! The contracts have no client collision trace; the client half uses
//! only trajectories and the rider transform, which need none.
//!
//! Slice 5a fills the spawn half; the ticking half is 5b.

mod common;

use common::{BoxEnt, BoxWorld};
use contracts::{
    Entity, EntityNum, GameFault, PlayerWords, Seat, TraceRequest, TraceResult, Vec3, World,
};
use world_entities::{
    Activation, Arrival, BinaryMover, Bobber, LumpFault, MoverChannel, MoverDelta, Pendulum,
    PushScratch, Rotator, TargetIndex, TrainLeg, TrainMover, Trajectory, aim_at_apex, angles_stock,
    hold_trajectory, movedir_from_angles, mover_rider_delta, parse_entity_lump,
    try_push_mover_team,
};

/// The fake world: only the entity lump is real, because spawning is
/// all this slice's consumer does with it.
struct FakeWorld {
    lump: Vec<u8>,
}

impl World for FakeWorld {
    fn set_entity_count(&mut self, _count: u32) -> Result<(), GameFault> {
        unreachable!("spawning never calls set_entity_count")
    }
    fn set_entity(&mut self, _num: EntityNum, _entity: &Entity) -> Result<(), GameFault> {
        unreachable!("spawning never calls set_entity")
    }
    fn set_player(&mut self, _seat: Seat, _state: &PlayerWords) -> Result<(), GameFault> {
        unreachable!("spawning never calls set_player")
    }
    fn link(&mut self, _num: EntityNum) -> Result<(), GameFault> {
        unreachable!("spawning never calls link")
    }
    fn unlink(&mut self, _num: EntityNum) -> Result<(), GameFault> {
        unreachable!("spawning never calls unlink")
    }
    fn set_brush_model(
        &mut self,
        _num: EntityNum,
        _name: &[u8],
    ) -> Result<(Vec3, Vec3), GameFault> {
        unreachable!("spawning never calls set_brush_model")
    }
    fn entities_in_box(&mut self, _mins: Vec3, _maxs: Vec3, _limit: usize) -> Vec<EntityNum> {
        unreachable!("spawning never calls entities_in_box")
    }
    fn trace(&mut self, _request: &TraceRequest) -> Result<TraceResult, GameFault> {
        unreachable!("spawning never calls trace")
    }
    fn point_contents(&mut self, _point: Vec3, _pass_entity: i32) -> Result<i32, GameFault> {
        unreachable!("spawning never calls point_contents")
    }
    fn entity_contact(
        &mut self,
        _mins: Vec3,
        _maxs: Vec3,
        _num: EntityNum,
        _capsule: bool,
    ) -> Result<bool, GameFault> {
        unreachable!("spawning never calls entity_contact")
    }
    fn in_pvs(&mut self, _a: Vec3, _b: Vec3, _ignore_portals: bool) -> Result<bool, GameFault> {
        unreachable!("spawning never calls in_pvs")
    }
    fn set_area_portal(&mut self, _num: EntityNum, _open: bool) -> Result<(), GameFault> {
        unreachable!("spawning never calls set_area_portal")
    }
    fn areas_connected(&mut self, _a: i32, _b: i32) -> bool {
        unreachable!("spawning never calls areas_connected")
    }
    fn map_entities(&self) -> &[u8] {
        &self.lump
    }
}

/// What the test game spawns, by its own classname table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spawned {
    World,
    Door,
    Plat,
    Button,
    Train,
    Corner,
    Bobber,
    Pendulum,
    Rotator,
    JumpPad,
    TargetPosition,
    SpawnPoint,
}

#[test]
fn server_spawns_from_stock_lump() {
    let world = FakeWorld {
        lump: common::STOCK_LUMP.to_vec(),
    };
    let mut spawned: Vec<(Spawned, usize)> = Vec::new();
    let mut targets = TargetIndex::new();
    let mut gravity = 800.0f32;
    let mut pad_velocity = None;
    let records: Vec<_> = parse_entity_lump(world.map_entities())
        .collect::<Result<_, _>>()
        .expect("fixture lump parses");
    // First pass: the target index, so the pad can aim at its apex.
    for record in &records {
        if let Some(name) = record.get("targetname") {
            targets.insert(name.as_bytes(), record.index());
        }
    }
    for record in &records {
        // The game's own gametype filter: nothing here is filtered,
        // but the shape is the game's, not the crate's.
        if record.get("notsingle").is_some() {
            continue;
        }
        let classname = record.get("classname").unwrap();
        let kind = match classname.as_bytes() {
            b"worldspawn" => {
                gravity = record.get("gravity").unwrap().f32_stock();
                Spawned::World
            }
            b"func_door" => {
                // Movedir from the stock angles, as SP_func_door does.
                let dir = movedir_from_angles(angles_stock(record));
                assert!(dir.iter().all(|v| v.is_finite()));
                Spawned::Door
            }
            b"func_plat" => Spawned::Plat,
            b"func_button" => {
                assert_eq!(movedir_from_angles(angles_stock(record)), [0.0, 0.0, -1.0]);
                Spawned::Button
            }
            b"func_train" => Spawned::Train,
            b"path_corner" => Spawned::Corner,
            b"func_bobbing" => {
                assert_eq!(record.get("spawnflags").unwrap().spawnflags_stock(), 1);
                Spawned::Bobber
            }
            b"func_pendulum" => Spawned::Pendulum,
            b"func_rotating" => Spawned::Rotator,
            b"trigger_push" => {
                let apex_id = targets
                    .first(record.get("target").unwrap().as_bytes())
                    .expect("pad apex resolves");
                let apex = records[apex_id].get("origin").unwrap().vec3_stock();
                pad_velocity = Some(aim_at_apex([0.0, 0.0, 0.0], apex, gravity).unwrap());
                Spawned::JumpPad
            }
            b"target_position" => Spawned::TargetPosition,
            b"info_player_deathmatch" => Spawned::SpawnPoint,
            other => panic!("unhandled classname {:?}", String::from_utf8_lossy(other)),
        };
        spawned.push((kind, record.index()));
    }
    assert_eq!(spawned.len(), 15);
    assert_eq!(gravity, 800.0);
    let velocity = pad_velocity.expect("jump pad aimed");
    assert!(velocity[1] > 0.0 && velocity[2] > 0.0);
    // The button targets the door team by name.
    assert_eq!(targets.first(b"gate_doors"), Some(1));
}

#[test]
fn malformed_lump_is_a_game_decision() {
    // Truncated mid-entity: the game gets the records before the
    // fault and the fault, and decides (here: refuse the map).
    let cut = common::STOCK_LUMP.len() / 2;
    let world = FakeWorld {
        lump: common::STOCK_LUMP[..cut].to_vec(),
    };
    let mut ok = 0;
    let mut fault = None;
    for item in parse_entity_lump(world.map_entities()) {
        match item {
            Ok(_) => ok += 1,
            Err(f) => fault = Some(f),
        }
    }
    assert!(ok > 0 && ok < 15, "records before the fault: {ok}");
    assert!(matches!(fault, Some(LumpFault::UnterminatedEntity { .. })));
    // The game's policy: a fault refuses the map. Another game could
    // spawn what parsed; the crate does not decide.
    let refuse_map = fault.is_some();
    assert!(refuse_map);
}

/// The test game's replicated trajectory store, indexed by entity.
struct Replicated {
    pos: Vec<Trajectory>,
    apos: Vec<Trajectory>,
}

impl Replicated {
    fn new(capacity: usize) -> Self {
        Replicated {
            pos: vec![Trajectory::stationary([0.0; 3]); capacity],
            apos: vec![Trajectory::stationary([0.0; 3]); capacity],
        }
    }
    fn apply(&mut self, num: EntityNum, update: world_entities::MoverUpdate) {
        match update.channel {
            MoverChannel::Origin => self.pos[num.index()] = update.trajectory,
            MoverChannel::Angles => self.apos[num.index()] = update.trajectory,
        }
    }
}

fn team_part(world: &BoxWorld, replicated: &Replicated, num: EntityNum, now: i32) -> MoverDelta {
    let ent = world.ent(num);
    MoverDelta::from_trajectories(
        num,
        &replicated.pos[num.index()],
        &replicated.apos[num.index()],
        now,
        ent.origin,
        ent.angles,
        (ent.mins, ent.maxs),
        (ent.absmin(), ent.absmax()),
    )
}

#[test]
fn doors_plat_train_run_for_a_minute() {
    // Spawned from the fixture's numbers: doors speed 200 wait 2,
    // plat height 128 speed 150, train speed 120 on its corners,
    // bobber height 24 period 3 phase 0.25 on x, pendulum swing 40.
    let mut world = BoxWorld::new(16);
    let door_a = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    let door_b = world.add(
        2,
        BoxEnt::new([128.0, 0.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    let plat = world.add(
        3,
        BoxEnt::new([256.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let train_ent = world.add(4, BoxEnt::new([256.0, 0.0, 64.0], [-32.0; 3], [32.0; 3]));
    let mut replicated = Replicated::new(16);
    let mut scratch = PushScratch::new();

    let mut door = BinaryMover::new(
        MoverChannel::Origin,
        [0.0, 0.0, 32.0],
        [0.0, 56.0, 32.0],
        200.0,
        2000,
    );
    // Unequal durations (leader 280 ms, member 560 ms) and a member
    // wait that must stay inert: only the leader's return timer runs.
    let mut door_member = BinaryMover::new(
        MoverChannel::Origin,
        [128.0, 0.0, 32.0],
        [128.0, -56.0, 32.0],
        100.0,
        500,
    );
    assert_ne!(door.duration_ms, door_member.duration_ms);
    let mut plat_mover = BinaryMover::new(
        MoverChannel::Origin,
        [256.0, 0.0, 0.0],
        [256.0, 0.0, 128.0],
        150.0,
        1000,
    );
    let corners = [
        TrainLeg {
            from: [256.0, 0.0, 64.0],
            to: [512.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 0,
        },
        TrainLeg {
            from: [512.0, 0.0, 64.0],
            to: [512.0, 256.0, 64.0],
            speed: 240.0,
            wait_ms: 0,
        },
        TrainLeg {
            from: [512.0, 256.0, 64.0],
            to: [256.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 1500,
        },
    ];
    let mut train = TrainMover::new(corners[0].from, 120.0);
    let mut leg = 0usize;
    let (update, _) = train.start_leg(corners[leg], 0);
    replicated.apply(train_ent, update);
    let bobber = Bobber {
        origin: [0.0; 3],
        axis: 0,
        height: 24.0,
        period_s: 3.0,
        phase: 0.25,
    };
    let pendulum = Pendulum {
        base_angles: [0.0; 3],
        swing_deg: 40.0,
        phase: 0.0,
        period_ms: Pendulum::period_ms(-64.0, 800.0),
    };
    let rotator = Rotator {
        base_angles: [0.0; 3],
        axis: world_entities::RotateAxis::Yaw,
        speed: 90.0,
    };
    let bob_traj = bobber.update().trajectory;
    let swing_traj = pendulum.update().trajectory;
    let spin_traj = rotator.update(0).trajectory;

    // The game's target table: arrival name -> firings.
    let mut fired: Vec<(&str, u32)> = Vec::new();
    let mut fire = |name: &'static str| {
        if let Some(entry) = fired.iter_mut().find(|(n, _)| *n == name) {
            entry.1 += 1;
        } else {
            fired.push((name, 1));
        }
    };

    for tick in 0..1200 {
        let now = tick * 50;
        if (tick == 5 || tick == 200)
            && let Activation::Move {
                state,
                at_ms,
                update,
            } = door.activate(now)
        {
            replicated.apply(door_a, update);
            let member_update = door_member.set_state(state, at_ms);
            replicated.apply(door_b, member_update);
        }
        if tick == 20
            && let Activation::Move { update, .. } = plat_mover.activate(now)
        {
            replicated.apply(plat, update);
        }
        // Door team, stock orchestration: the team push is skipped
        // while the leader is stationary (G_RunMover), each part
        // arrives on its own duration after a successful push, and
        // only the leader's return timer runs, carrying the
        // MatchTeam state for the member.
        let leader_moving = matches!(
            door.state,
            world_entities::BinaryMoverState::Moving1To2
                | world_entities::BinaryMoverState::Moving2To1
        );
        let moved = leader_moving && {
            let parts = [
                team_part(&world, &replicated, door_a, now),
                team_part(&world, &replicated, door_b, now),
            ];
            try_push_mover_team(&parts, &mut world, &mut scratch).is_ok()
        };
        let step = door.step(now, moved);
        if let Some(update) = step.update {
            replicated.apply(door_a, update);
        }
        if leader_moving {
            let member_step = door_member.step_member(now, moved);
            if let Some(update) = member_step.update {
                replicated.apply(door_b, update);
            }
        }
        if let Some((state, at_ms)) = step.team_state {
            let member_update = door_member.set_state(state, at_ms);
            replicated.apply(door_b, member_update);
        }
        match step.arrival {
            Some(Arrival::Pos2) => fire("gate_doors_open"),
            Some(Arrival::Pos1) => fire("gate_doors_closed"),
            _ => {}
        }
        // Plat.
        let parts = [team_part(&world, &replicated, plat, now)];
        let moved = try_push_mover_team(&parts, &mut world, &mut scratch).is_ok();
        let step = plat_mover.step(now, moved);
        if let Some(update) = step.update {
            replicated.apply(plat, update);
        }
        if step.arrival == Some(Arrival::Pos2) {
            fire("plat_top");
        }
        // Train.
        let parts = [team_part(&world, &replicated, train_ent, now)];
        let moved = try_push_mover_team(&parts, &mut world, &mut scratch).is_ok();
        let step = train.step(now, moved);
        if let Some(update) = step.update {
            replicated.apply(train_ent, update);
        }
        if step.arrival == Some(Arrival::LegEnd) {
            fire("train_corner");
            leg = (leg + 1) % corners.len();
            let (update, _) = train.start_leg(corners[leg], now);
            replicated.apply(train_ent, update);
        }
        // Sine and linear movers just evaluate.
        assert!(bob_traj.position_at(now)[0].abs() <= 24.0);
        assert!(swing_traj.position_at(now)[2].abs() <= 40.0);
    }
    let count = |name: &str| fired.iter().find(|(n, _)| *n == name).map_or(0, |e| e.1);
    assert!(count("gate_doors_open") >= 2, "{fired:?}");
    assert!(count("gate_doors_closed") >= 2, "{fired:?}");
    assert_eq!(count("plat_top"), 1);
    assert!(count("train_corner") >= 10, "{fired:?}");
    assert_eq!(door.state, world_entities::BinaryMoverState::Pos1);
    assert!(spin_traj.position_at(60000)[1] > 5000.0);
}

#[test]
fn blocked_door_reverses_by_game_policy() {
    let mut world = BoxWorld::new(16);
    let door_ent = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    let mut replicated = Replicated::new(16);
    let mut scratch = PushScratch::new();
    let mut door = BinaryMover::new(
        MoverChannel::Origin,
        [0.0, 0.0, 32.0],
        [0.0, 56.0, 32.0],
        200.0,
        500,
    );
    if let Activation::Move { update, .. } = door.activate(0) {
        replicated.apply(door_ent, update);
    }
    // Open fully.
    for tick in 0..20 {
        let now = tick * 50;
        let parts = [team_part(&world, &replicated, door_ent, now)];
        let moved = try_push_mover_team(&parts, &mut world, &mut scratch).is_ok();
        let step = door.step(now, moved);
        if let Some(update) = step.update {
            replicated.apply(door_ent, update);
        }
        if step.arrival == Some(Arrival::Pos2) {
            break;
        }
    }
    assert_eq!(door.state, world_entities::BinaryMoverState::Pos2);
    // Park a box in the doorway with a wall behind it, then let the
    // return run into it.
    let mut bx = BoxEnt::new([0.0, 0.0, 16.0], [-16.0; 3], [16.0; 3]);
    bx.pushable = true;
    let bx = world.add(2, bx);
    let _wall = world.add(3, BoxEnt::new([0.0, -40.0, 16.0], [-16.0; 3], [16.0; 3]));
    let mut blocked = None;
    for tick in 20..200 {
        let now = tick * 50;
        let before = world.ent(door_ent).origin;
        let parts = [team_part(&world, &replicated, door_ent, now)];
        match try_push_mover_team(&parts, &mut world, &mut scratch) {
            Ok(()) => {
                let step = door.step(now, true);
                if let Some(update) = step.update {
                    replicated.apply(door_ent, update);
                }
            }
            Err(e) => {
                blocked = Some(e);
                // Rolled back to where the tick began.
                assert_eq!(world.ent(door_ent).origin, before);
                // Game policy: hold the team by the frame, then
                // reverse the door (Blocked_Door's Use_BinaryMover).
                replicated.pos[door_ent.index()] =
                    hold_trajectory(replicated.pos[door_ent.index()], 50);
                replicated.apos[door_ent.index()] =
                    hold_trajectory(replicated.apos[door_ent.index()], 50);
                match door.activate(now) {
                    Activation::Move { state, update, .. } => {
                        assert_eq!(state, world_entities::BinaryMoverState::Moving1To2);
                        replicated.apply(door_ent, update);
                    }
                    other => panic!("expected reversal, got {other:?}"),
                }
                break;
            }
        }
    }
    let blocked = blocked.expect("door blocks on the parked box");
    assert_eq!(blocked.mover, door_ent);
    assert_eq!(blocked.obstacle, bx);
    assert_eq!(world.ent(bx).origin, [0.0, 0.0, 16.0]);
}

#[test]
fn client_rider_prediction_agrees_with_server() {
    let mut world = BoxWorld::new(16);
    let plat = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let mut player = BoxEnt::new([0.0, 0.0, 16.0], [-16.0, -16.0, -16.0], [16.0, 16.0, 16.0]);
    player.pushable = true;
    player.ground = Some(plat);
    let player = world.add(2, player);
    let mut replicated = Replicated::new(16);
    let mut scratch = PushScratch::new();
    let mut plat_mover = BinaryMover::new(
        MoverChannel::Origin,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 128.0],
        150.0,
        1000,
    );
    if let Activation::Move { update, .. } = plat_mover.activate(0) {
        replicated.apply(plat, update);
    }
    for tick in 0..40 {
        let now = tick * 50;
        // Client prediction from the replicated trajectory: pre-move
        // pivot, combined summation (CG_AdjustPositionForMover).
        let plat_before = world.ent(plat).origin;
        let player_before = world.ent(player).origin;
        let predicted_origin = replicated.pos[plat.index()].position_at(now);
        let translation = [
            predicted_origin[0] - plat_before[0],
            predicted_origin[1] - plat_before[1],
            predicted_origin[2] - plat_before[2],
        ];
        let delta = mover_rider_delta(plat_before, translation, [0.0; 3], player_before);
        let predicted = delta.apply_combined(player_before);
        // Server push.
        let parts = [team_part(&world, &replicated, plat, now)];
        let moved = try_push_mover_team(&parts, &mut world, &mut scratch).is_ok();
        assert!(moved);
        let step = plat_mover.step(now, moved);
        if let Some(update) = step.update {
            replicated.apply(plat, update);
        }
        let server = world.ent(player).origin;
        for lane in 0..3 {
            assert!(
                (predicted[lane] - server[lane]).abs() < 0.001,
                "tick {tick} lane {lane}: predicted {predicted:?} server {server:?}"
            );
        }
    }
    assert!(world.ent(player).origin[2] > 100.0);
}
