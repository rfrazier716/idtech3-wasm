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

use contracts::{
    Entity, EntityNum, GameFault, PlayerWords, Seat, TraceRequest, TraceResult, Vec3, World,
};
use world_entities::{
    LumpFault, TargetIndex, aim_at_apex, angles_stock, movedir_from_angles, parse_entity_lump,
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

#[test]
#[ignore = "fill 5b: 1200 ticks at 50 ms: doors open and close on use, the train loops its corners, bobber and pendulum swing; arrivals fire the test's target table"]
fn doors_plat_train_run_for_a_minute() {}

#[test]
#[ignore = "fill 5b: a box parked in a closing door: PushBlocked, the game holds the team and reverses the door by its own rule"]
fn blocked_door_reverses_by_game_policy() {}

#[test]
#[ignore = "fill 5b: a player riding the plat: client prediction with apply_combined and the pre-move pivot lands within tolerance of the server's pushed origin each tick"]
fn client_rider_prediction_agrees_with_server() {}
