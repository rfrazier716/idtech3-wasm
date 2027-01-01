//! Bounded, oldest-evicting pools.
//!
//! Oracle: `oracle_local_ents` transcribes `CG_InitLocalEntities`,
//! `CG_AllocLocalEntity`, `CG_FreeLocalEntity` and the backwards walk in
//! `CG_AddLocalEntities` (`engine/code/cgame/cg_localents.c`) over an
//! index array (the linked lists as `prev`/`next` indices), recording
//! the visit order and which entity each alloc evicts.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: seeded streams of spawns and removals at capacities 1, 2, 7 and 512: live set and oldest-first order equal the oracle's active list after every operation"]
fn seeded_spawn_free_streams_match_stock_lists() {}

#[test]
#[ignore = "fill: spawn into a full pool returns the oldest item, the new item is newest, len stays capacity"]
fn full_pool_evicts_oldest_and_returns_it() {}

#[test]
#[ignore = "fill: capacity 0: spawn returns Some(item) itself, pool stays empty, step visits nothing"]
fn zero_capacity_hands_back_every_spawn() {}

#[test]
#[ignore = "fill: step and retain_step visit in spawn order; survivors keep relative order after removals in the middle"]
fn step_visits_oldest_to_newest() {}

#[test]
#[ignore = "fill: a stepping effect spawns a child: the child is stepped once this pass after every older effect, in spawn order (stock walk order, oracle visit list)"]
fn children_spawned_in_step_are_stepped_same_pass() {}

#[test]
#[ignore = "fill: a child spawned this pass spawns again: that grandchild is live but first stepped next pass; a self-replicating effect finishes the pass (bounded work)"]
fn grandchildren_wait_for_next_pass() {}

#[test]
#[ignore = "fill: full pool, step spawns k children: the k oldest live effects (already stepped) are evicted, len stays capacity"]
fn spawns_in_a_full_pool_evict_oldest_at_merge() {}

#[test]
#[ignore = "fill: one pass spawns more than capacity children: only the newest capacity children survive, in order"]
fn more_spawns_than_capacity_keep_newest() {}

#[test]
#[ignore = "fill: capacity is reserved at construction: after any stream, capacity() is unchanged and steady-state spawn/step allocate nothing (see zero_alloc.rs)"]
fn storage_never_grows() {}

#[test]
#[ignore = "fill: clear empties live and pending, capacity unchanged, next spawns behave as fresh"]
fn clear_keeps_capacity() {}

#[test]
#[ignore = "fill: get(0) is oldest, get(len-1) and newest_mut are newest; out of range None"]
fn get_and_newest_mut_follow_age_order() {}
