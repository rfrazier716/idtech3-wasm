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

use common::*;
use map_scripting::catalog::BehaviorCatalog;
use map_scripting::json::JsonLimits;
use map_scripting::{
    DiagnosticKind, EventTarget, LoadPolicy, MapScripting, RuntimeLimits, companion_path,
};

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
            &DiagnosticKind::ZeroDelayCycle(vec!["stock_10".to_string(), "stock_11".to_string()]),
            &DiagnosticKind::ZeroDelayCycle(vec!["stock_14".to_string()])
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

fn stock_rand_after(seed: i32, draws: usize) -> i32 {
    let mut seed = seed;
    for _ in 0..draws {
        seed = seed.wrapping_mul(69069).wrapping_add(1);
    }
    seed & 0x7fff
}

#[test]
fn trigger_chain_plays_like_stock() {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame {
        door_travel_ticks: 1,
        ..FakeGame::default()
    };
    let mut rng = StockRand { seed: 99 };
    // Draw 1: target_delay's wait_stock (the nested dispatch runs
    // before trigger_multiple's own wait_stock draw 2). Draw 3:
    // gate_opened's pick_one over the lights.
    let delay_due = oracle::next_think(1000, 1.5, 0.25, stock_rand_after(99, 1));
    let fire = (delay_due + 49) / 50 * 50;
    let mut targetnames = vec![None; 10];
    for name in targetnames.iter_mut().skip(7) {
        *name = Some("lights");
    }
    let picked = oracle::pick_target(&targetnames, "lights", stock_rand_after(99, 3)).unwrap();
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "trigger",
        Some(ent(20)),
        1000,
        &mut rng,
    );
    for t in (1050..6000).step_by(50) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    let log: Vec<_> = game
        .calls
        .iter()
        .map(|c| (c.action, c.subject.map(|e| e.get()), c.time_ms))
        .collect();
    assert_eq!(
        log,
        vec![
            ("door_move", Some(4), fire),
            ("door_move", Some(5), fire),
            ("door_move", Some(4), fire + 50),
            ("announce", Some(4), fire + 50),
            ("light_toggle", Some(picked as u32), fire + 550),
        ]
    );
    assert!(game.calls.iter().all(|c| c.activator == Some(ent(20))));
    let stage = scripting.register(b"stage").unwrap();
    assert_eq!(scripting.read_register(stage, None), Some(1));
}

#[test]
fn timers_play_like_stock() {
    // func_timer wait 1 random 1: SP_func_timer clamps random to
    // wait - FRAMETIME = -99 (seconds vs milliseconds), so periods
    // are wild; assert against the oracle iteration, not a period.
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 4242 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(12)),
        "use",
        Some(ent(12)),
        0,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 3, "START_ON fires all lights at spawn");
    let due = oracle::next_think(0, 1.0, -99.0, stock_rand_after(4242, 1));
    let fire = if due <= 0 { 50 } else { (due + 49) / 50 * 50 };
    for t in (50..=fire).step_by(50) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    assert_eq!(game.calls.len(), 6, "second period at oracle due {due}");
    assert!(game.calls[3..].iter().all(|c| c.time_ms == fire));

    // trigger_always: stock thinks at level.time + 300 and uses its
    // targets; the game emits round_begin on it at spawn + 300.
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(13)),
        "round_begin",
        None,
        300,
        &mut rng,
    );
    let log: Vec<_> = game
        .calls
        .iter()
        .map(|c| (c.action, c.subject.map(|e| e.get()), c.time_ms))
        .collect();
    assert_eq!(
        log,
        vec![
            ("door_move", Some(4), 300),
            ("announce", Some(4), 300),
            ("door_move", Some(5), 300),
        ]
    );
}

#[test]
fn relay_cycle_is_cut_not_crashed() {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(10)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(
        report.started,
        u32::from(map_scripting::RuntimeLimits::DEFAULT.max_recursion_depth)
    );
    assert_eq!(report.depth_capped, 1);
    // The server keeps ticking and other chains still run.
    scripting.tick(&mut registry, &mut game, 50, &mut rng);
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(6)),
        "use",
        None,
        50,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 1);
    assert_eq!(game.calls[0].action, "light_toggle");
}

#[test]
fn detach_and_restart_replay() {
    let run = |scripting: &mut map_scripting::MapScripting,
               registry: &mut map_scripting::ActionRegistry<FakeGame>,
               game: &mut FakeGame,
               detach_at_announce: bool| {
        let mut rng = StockRand { seed: 99 };
        emit(
            scripting,
            registry,
            game,
            EventTarget::Entity(ent(1)),
            "trigger",
            Some(ent(20)),
            1000,
            &mut rng,
        );
        for t in (1050..6000).step_by(50) {
            scripting.tick(registry, game, t, &mut rng);
            if detach_at_announce
                && game.calls.iter().any(|c| c.action == "announce")
                && scripting.members(scripting.group(b"lights").unwrap()).len() == 3
            {
                // Free a light mid-sequence, before the pick fires.
                scripting.detach_entity(ent(8));
            }
        }
    };
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame {
        door_travel_ticks: 1,
        ..FakeGame::default()
    };
    run(&mut scripting, &mut registry, &mut game, true);
    let first = game.calls.clone();
    assert!(
        first
            .iter()
            .filter(|c| c.action == "light_toggle")
            .all(|c| c.subject != Some(ent(8))),
        "detached light was picked: {first:?}"
    );
    let stage = scripting.register(b"stage").unwrap();
    assert_eq!(scripting.read_register(stage, None), Some(1));
    // map_restart: reset restores stage, keeps bindings and groups
    // (the detached light stays gone), and the same seed replays
    // the same log.
    scripting.reset(0);
    assert_eq!(scripting.read_register(stage, None), Some(0));
    assert_eq!(scripting.active(), 0);
    game.calls.clear();
    game.door_travel_ticks = 1;
    run(&mut scripting, &mut registry, &mut game, false);
    assert_eq!(game.calls, first);
}
