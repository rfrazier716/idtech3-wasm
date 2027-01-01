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

use common::{COMPANION, ent, game_registry, stock_bindings};
use map_scripting::catalog::BehaviorCatalog;
use map_scripting::json::JsonLimits;
use map_scripting::{DiagnosticKind, LoadPolicy, MapScripting, RuntimeLimits, companion_path};

struct FakeVfs {
    files: Vec<(String, Vec<u8>)>,
}

impl contracts::Vfs for FakeVfs {
    fn read(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let path = std::str::from_utf8(path).ok()?;
        self.files
            .iter()
            .find(|(name, _)| name == path)
            .map(|(_, bytes)| bytes.clone())
    }
    fn list(&mut self, _dir: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

#[test]
fn game_loads_stock_map_and_companion() {
    // Startup: the game's vocabulary and its catalog for Caulk.
    let registry = game_registry();
    let catalog = registry.export_catalog();
    assert_eq!(catalog.actions.len(), 6);
    assert_eq!(
        BehaviorCatalog::from_json(catalog.to_json().as_bytes()).unwrap(),
        catalog
    );

    // ServerGame::init: walk the lump, apply the classname table
    // (common::stock_bindings, as a game would), read the companion
    // through the Vfs at companion_path.
    let mut script = stock_bindings();
    let mut vfs = FakeVfs {
        files: vec![(companion_path("fixture"), COMPANION.to_vec())],
    };
    let bytes = contracts::Vfs::read(&mut vfs, companion_path("fixture").as_bytes()).unwrap();
    script.add_companion(&bytes, JsonLimits::DEFAULT).unwrap();

    let (scripting, report) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .expect("the fixture map loads under Strict");
    // Only the zero-delay cycle warnings: loop_a/loop_b and the
    // narcissus self-relay. The scaffold expected an "empty GATE
    // case" warning too, but stock G_Find compares targetnames with
    // Q_stricmp, so gate and GATE are one group with both doors in
    // it and nothing is empty; that expectation was wrong.
    assert_eq!(report.errors().count(), 0);
    assert_eq!(
        report
            .diagnostics
            .iter()
            .map(|d| &d.kind)
            .collect::<Vec<_>>(),
        vec![
            &DiagnosticKind::ZeroDelayCycle,
            &DiagnosticKind::ZeroDelayCycle
        ]
    );
    let gate = scripting.group(b"gate").unwrap();
    assert_eq!(scripting.group(b"GATE"), Some(gate));
    assert_eq!(scripting.members(gate), &[ent(4), ent(5)]);
    assert_eq!(
        scripting.members(scripting.group(b"lights").unwrap()),
        &[ent(7), ent(8), ent(9)]
    );
    for name in [&b"gate_opened"[..], b"intro"] {
        assert!(scripting.sequence(name).is_some(), "{name:?}");
    }
    assert!(scripting.register(b"stage").is_some());
    assert!(scripting.register(b"flags").is_some());
}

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
