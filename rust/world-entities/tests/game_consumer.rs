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
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 5a: walk STOCK_LUMP through a fake World::map_entities, spawn with the test's own classname table and filter, resolve targets, aim the jump pad"]
fn server_spawns_from_stock_lump() {}

#[test]
#[ignore = "fill 5a: a truncated lump: the game gets the records before the fault and the fault, and decides (here: refuse the map)"]
fn malformed_lump_is_a_game_decision() {}

#[test]
#[ignore = "fill 5b: 1200 ticks at 50 ms: doors open and close on use, the train loops its corners, bobber and pendulum swing; arrivals fire the test's target table"]
fn doors_plat_train_run_for_a_minute() {}

#[test]
#[ignore = "fill 5b: a box parked in a closing door: PushBlocked, the game holds the team and reverses the door by its own rule"]
fn blocked_door_reverses_by_game_policy() {}

#[test]
#[ignore = "fill 5b: a player riding the plat: client prediction with apply_combined and the pre-move pivot lands within tolerance of the server's pushed origin each tick"]
fn client_rider_prediction_agrees_with_server() {}
