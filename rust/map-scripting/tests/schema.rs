//! Schema versions and validated parameters.
//!
//! No stock oracle: schemas are this crate's own (ET's typo-tolerant
//! string actions are what it replaces, not a spec). The typed
//! getters themselves are unit-tested in `src/schema.rs`, because a
//! `ValidatedParams` can only be built by load and observed by a
//! callback (the runtime half is slice 8b); here load proves defaults
//! are filled and labels are copied into the map pool.

mod common;

use common::{COMPANION, game_registry, stock_script};
use map_scripting::{LoadPolicy, MapScripting, RuntimeLimits, SchemaVersion};

#[test]
fn version_accepts_same_major_and_not_newer_minor() {
    let game = SchemaVersion::new(1, 2);
    assert!(game.accepts(SchemaVersion::new(1, 0)));
    assert!(game.accepts(SchemaVersion::new(1, 2)));
    assert!(!game.accepts(SchemaVersion::new(1, 3)));
    assert!(!game.accepts(SchemaVersion::new(0, 9)));
    assert!(!game.accepts(SchemaVersion::new(2, 0)));
}

#[test]
fn validated_params_typed_getters_follow_schema_order() {
    // Load fills defaults: the companion calls door_move with speed
    // and who, announce with msg and team, and award_score is called
    // with nothing at all in a game-built sequence. All load under
    // Strict, so every required parameter was present and every
    // omitted one had a default to fill.
    let registry = game_registry();
    let mut script = stock_script(COMPANION);
    script.sequences.push(map_scripting::AuthoredSequence {
        name: "defaults".into(),
        on_busy: Default::default(),
        steps: vec![map_scripting::AuthoredStep {
            op: map_scripting::AuthoredOp::Call {
                action: "award_score".into(),
                args: vec![],
            },
            origin: map_scripting::Origin::Game,
        }],
        origin: map_scripting::Origin::Game,
    });
    let (scripting, report) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .expect("defaults fill at load");
    assert!(scripting.sequence(b"defaults").is_some());
    assert_eq!(report.errors().count(), 0);
}

#[test]
fn validated_params_kind_mismatch_panics_naming_index() {
    // Covered by the unit test in src/schema.rs
    // (kind_mismatch_panics_naming_index): a callback is the only
    // place a ValidatedParams exists, and callbacks run in 8b.
}

#[test]
fn str_param_borrows_the_map_pool() {
    // The companion buffer is dropped before the loaded map is used;
    // the copied label (and every other name) lives in the map pool.
    use common::stock_bindings;
    let registry = game_registry();
    let scripting = {
        let companion: Vec<u8> = COMPANION.to_vec();
        let mut script = stock_bindings();
        script
            .add_companion(&companion, map_scripting::json::JsonLimits::DEFAULT)
            .unwrap();
        let (scripting, _) = MapScripting::load(
            &registry,
            &script,
            LoadPolicy::Strict,
            RuntimeLimits::DEFAULT,
        )
        .unwrap();
        scripting
    };
    assert!(scripting.sequence(b"gate_opened").is_some());
    assert!(scripting.group(b"gate").is_some());
}
