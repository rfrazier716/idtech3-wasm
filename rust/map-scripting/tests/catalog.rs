//! The serializable action catalog Caulk reads.

mod common;

use common::{FakeGame, game_registry};
use map_scripting::catalog::{
    BehaviorCatalog, CatalogAction, CatalogAlias, CatalogDefault, CatalogError, CatalogKind,
    CatalogParam,
};
use map_scripting::{ActionRegistry, ActionSpec, Invocation, SchemaVersion, StepOutcome};

fn noop(_: &mut FakeGame, _: &mut Invocation<'_>) -> StepOutcome {
    StepOutcome::Done
}

#[test]
fn export_mirrors_registry() {
    let mut registry = game_registry();
    registry
        .alias("door_use", "door_toggle", SchemaVersion::new(1, 1))
        .unwrap();
    let catalog = registry.export_catalog();
    assert_eq!(catalog.schema, SchemaVersion::new(1, 2));
    assert_eq!(catalog.actions.len(), 6);
    assert_eq!(catalog.actions[0].name, "door_move");
    assert!(catalog.actions[0].blocking);
    assert_eq!(catalog.actions[0].doc, "move a door");
    assert_eq!(catalog.actions[0].params.len(), 2);
    assert_eq!(
        catalog.aliases,
        vec![CatalogAlias {
            name: "door_use".into(),
            target: "door_toggle".into(),
            since: SchemaVersion::new(1, 1),
        }]
    );
    assert_eq!(
        catalog.events,
        vec!["use", "trigger", "opened", "round_begin", "round_start"]
    );
}

#[test]
fn catalog_json_round_trips_every_kind_and_default() {
    let mut registry = game_registry();
    registry
        .alias("door_use", "door_toggle", SchemaVersion::new(1, 1))
        .unwrap();
    let catalog = registry.export_catalog();
    let bytes = catalog.to_json();
    let back = BehaviorCatalog::from_json(bytes.as_bytes()).unwrap();
    assert_eq!(back, catalog);
    // Every kind and default form is present in the fixture registry.
    let kinds: Vec<&CatalogKind> = catalog
        .actions
        .iter()
        .flat_map(|a| a.params.iter().map(|p| &p.kind))
        .collect();
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::Int { .. })));
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::Float { .. })));
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::Bool)));
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::Enum(_))));
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::EntityRef)));
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::Str { .. })));
    assert!(kinds.iter().any(|k| matches!(k, CatalogKind::Vec3)));
    let defaults: Vec<&CatalogDefault> = catalog
        .actions
        .iter()
        .flat_map(|a| a.params.iter().filter_map(|p| p.default.as_ref()))
        .collect();
    assert!(defaults.iter().any(|d| matches!(d, CatalogDefault::Int(_))));
    assert!(
        defaults
            .iter()
            .any(|d| matches!(d, CatalogDefault::Float(_)))
    );
    assert!(
        defaults
            .iter()
            .any(|d| matches!(d, CatalogDefault::Bool(_)))
    );
    assert!(
        defaults
            .iter()
            .any(|d| matches!(d, CatalogDefault::Enum(_)))
    );
    assert!(
        defaults
            .iter()
            .any(|d| matches!(d, CatalogDefault::NoEntity))
    );
    assert!(defaults.iter().any(|d| matches!(d, CatalogDefault::Str(_))));
    assert!(
        defaults
            .iter()
            .any(|d| matches!(d, CatalogDefault::Vec3(_)))
    );
}

#[test]
fn catalog_bytes_are_canonical() {
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    registry
        .register(
            ActionSpec {
                name: "ping",
                params: &[],
                blocking: false,
                doc: "say \"hi\"\\n",
            },
            noop,
        )
        .unwrap();
    registry.declare_event("use").unwrap();
    let bytes = registry.export_catalog().to_json();
    assert_eq!(
        bytes.as_bytes(),
        br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping","blocking":false,"doc":"say \"hi\"\\n","params":[]}],"aliases":[],"events":["use"]}"#
    );
    // Same registry, same bytes, every time.
    assert_eq!(registry.export_catalog().to_json(), bytes);
}

#[test]
fn unknown_format_refused_unknown_keys_ignored() {
    assert_eq!(
        BehaviorCatalog::from_json(br#"{"format":2,"schema":[1,0],"actions":[]}"#),
        Err(CatalogError::UnknownFormat { offset: 10 })
    );
    assert_eq!(
        BehaviorCatalog::from_json(br#"{"schema":[1,0],"actions":[]}"#),
        Err(CatalogError::UnknownFormat { offset: 0 })
    );
    let catalog = BehaviorCatalog::from_json(
        br#"{"format":1,"schema":[3,4],"future":true,"actions":[{"name":"ping","params":[],"later":[1]}],"aliases":[],"events":["use"],"extra":{}}"#,
    )
    .unwrap();
    assert_eq!(catalog.schema, SchemaVersion::new(3, 4));
    assert_eq!(catalog.actions.len(), 1);
    assert_eq!(catalog.events, vec!["use".to_string()]);
}

#[test]
fn shape_errors_carry_offsets() {
    // Missing schema points at the root; a bad kind at its value.
    assert!(matches!(
        BehaviorCatalog::from_json(br#"{"format":1,"actions":[]}"#),
        Err(CatalogError::Shape { offset: 0, .. })
    ));
    let bad_kind = br#"{"format":1,"schema":[1,0],"actions":[{"name":"a","params":[{"name":"p","kind":"wat"}]}]}"#;
    let offset = bad_kind.windows(5).position(|w| w == b"\"wat\"").unwrap();
    assert_eq!(
        BehaviorCatalog::from_json(bad_kind),
        Err(CatalogError::Shape {
            offset,
            what: "param kind"
        })
    );
    // A default outside its bounds is a shape error, not a panic.
    assert!(matches!(
        BehaviorCatalog::from_json(
            br#"{"format":1,"schema":[1,0],"actions":[{"name":"a","params":[{"name":"p","kind":"int","min":0,"max":5,"default":9}]}]}"#
        ),
        Err(CatalogError::Shape { .. })
    ));
    // Broken JSON reports through the JSON error.
    assert!(matches!(
        BehaviorCatalog::from_json(b"{"),
        Err(CatalogError::Json(_))
    ));
}

#[test]
fn floats_round_trip_shortest_and_negative_zero() {
    let catalog = BehaviorCatalog {
        schema: SchemaVersion::new(1, 0),
        actions: vec![CatalogAction {
            name: "probe".into(),
            blocking: false,
            doc: String::new(),
            params: vec![
                CatalogParam {
                    name: "a".into(),
                    kind: CatalogKind::Float {
                        min: -0.0,
                        max: 0.1,
                    },
                    default: Some(CatalogDefault::Float(-0.0)),
                },
                CatalogParam {
                    name: "v".into(),
                    kind: CatalogKind::Vec3,
                    default: Some(CatalogDefault::Vec3([1.0 / 3.0, -0.0, 123456.0])),
                },
            ],
        }],
        aliases: vec![],
        events: vec![],
    };
    let bytes = catalog.to_json();
    let text = bytes.clone();
    assert!(text.contains("-0.0"), "{text}");
    assert!(text.contains("0.1"), "{text}");
    let back = BehaviorCatalog::from_json(bytes.as_bytes()).unwrap();
    // Bit-exact, including the sign of zero.
    let CatalogKind::Float { min, max } = back.actions[0].params[0].kind else {
        panic!("kind changed");
    };
    assert_eq!(min.to_bits(), (-0.0f32).to_bits());
    assert_eq!(max.to_bits(), 0.1f32.to_bits());
    assert_eq!(back, catalog);
}

#[test]
fn catalog_reader_refuses_names_no_registry_writes() {
    // Duplicate names across the one namespace, a bad charset, an
    // alias to a missing action, and duplicate parameter/enum
    // names are refused instead of handed to a tool as truth.
    for doc in [
        &br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping"},{"name":"ping"}]}"#[..],
        br#"{"format":1,"schema":[1,0],"actions":[{"name":"Ping"}]}"#,
        br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping"}],"events":["ping"]}"#,
        br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping"}],"aliases":[{"name":"pong","target":"missing","since":[1,0]}]}"#,
        br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping","params":[{"name":"x","kind":"bool"},{"name":"x","kind":"bool"}]}]}"#,
        br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping","params":[{"name":"x","kind":"enum","names":["a","a"]}]}]}"#,
    ] {
        assert!(
            map_scripting::BehaviorCatalog::from_json(doc).is_err(),
            "{}",
            String::from_utf8_lossy(doc)
        );
    }
    let ok = br#"{"format":1,"schema":[1,0],"actions":[{"name":"ping"}],"aliases":[{"name":"pong","target":"ping","since":[1,0]}],"events":["use"]}"#;
    assert!(map_scripting::BehaviorCatalog::from_json(ok).is_ok());
}
