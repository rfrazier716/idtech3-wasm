//! Plays the game consumer end to end, server side only.
//!
//! The test game is OpenArena-shaped and owns every policy: it builds
//! an `ActionRegistry<FakeGame>` at startup (`door_move` answering
//! `Pending` while its fake mover travels, `announce` with an enum team
//! and a label, `light_toggle`, `award_score`), declares its events
//! (`use`, `trigger`, `opened`, `round_begin`, `round_start`), and
//! exports the catalog. At `ServerGame::init` it reads
//! `contracts::World::map_entities()` from a fake world, walks it with
//! `world_entities::parse_entity_lump`, applies its own classname table
//! (in this test, as in a game): `target_relay`, `target_delay`,
//! `func_timer`, `trigger_always` and `trigger_multiple` become
//! game-built sequences from their stock keys (`wait`, `delay`,
//! `random`, `spawnflags` read by the game with `FieldValue`), every
//! entity's pairs become an `EntityBinding`, and the companion file is
//! served by a fake `contracts::Vfs` at `companion_path`. It loads under
//! Strict, then ticks every 50 ms from `InitInfo::random_seed`-seeded
//! `StockRand`, emits `trigger` when its fake player touches the
//! trigger, detaches an entity it frees, and resets on `map_restart`.
//!
//! Verdict from the call log only: times and order of every action,
//! compared against the stock oracles for the stock-entity chain.
//!
//! Slice 8a fills the startup and load half; the ticking half is 8b.

mod common;

#[test]
#[ignore = "fill 8a: registry, catalog export, lump walk with world-entities, game-built stock sequences, companion via fake Vfs, Strict load with only the expected warnings (empty GATE case, loop_a/loop_b zero-delay cycle)"]
fn game_loads_stock_map_and_companion() {}

#[test]
#[ignore = "fill 8b: touch trigger at t=1000: relay, delay at oracle::next_think, both gate doors in entity order with the player as activator, gate_opened runs announce, waits, picks a light, door_move Pending until travel ends; call log golden"]
fn trigger_chain_plays_like_stock() {}

#[test]
#[ignore = "fill 8b: func_timer START_ON toggles lights at stock times for 10 s; trigger_always fires the gate at its spawn delay"]
fn timers_play_like_stock() {}

#[test]
#[ignore = "fill 8b: loop_a emitted: runs max_recursion_depth levels, reported, server keeps ticking"]
fn relay_cycle_is_cut_not_crashed() {}

#[test]
#[ignore = "fill 8b: game frees a light mid-sequence and detaches it; later picks never choose it; map_restart reset restores stage and replays the same log from round_begin"]
fn detach_and_restart_replay() {}
