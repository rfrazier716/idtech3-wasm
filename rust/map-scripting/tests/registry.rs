//! Build-time action and event registry.

mod common;

use common::{FakeGame, game_registry};
use map_scripting::{
    ActionHandler, ActionId, ActionRegistry, ActionSpec, EventId, Invocation, ParamDefault,
    ParamKind, ParamSpec, RegistryError, SchemaVersion, StepOutcome,
};

fn spec(name: &'static str) -> ActionSpec {
    ActionSpec {
        name,
        params: &[],
        blocking: false,
        doc: "",
    }
}

fn noop(_: &mut FakeGame, _: &mut Invocation<'_>) -> StepOutcome {
    StepOutcome::Done
}

#[test]
fn register_assigns_dense_ids_in_order() {
    let registry = game_registry();
    assert_eq!(registry.action_count(), 6);
    assert_eq!(registry.event_count(), 5);
    assert_eq!(registry.spec(ActionId(0)).unwrap().name, "door_move");
    assert_eq!(registry.spec(ActionId(5)).unwrap().name, "ping");
    assert_eq!(registry.spec(ActionId(6)), None);
    assert_eq!(registry.event_name(EventId(0)), Some("use"));
    assert_eq!(registry.resolve(b"announce"), Some((ActionId(2), None)));
    assert_eq!(registry.event(b"opened"), Some(EventId(2)));
}

#[test]
fn duplicate_action_alias_or_event_names_refused() {
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    registry.register(spec("door"), noop).unwrap();
    registry
        .alias("door_old", "door", SchemaVersion::new(1, 1))
        .unwrap();
    registry.declare_event("opened").unwrap();
    // Every collision across the three namespaces is DuplicateName.
    assert_eq!(
        registry.register(spec("door"), noop),
        Err(RegistryError::DuplicateName("door"))
    );
    assert_eq!(
        registry.register(spec("door_old"), noop),
        Err(RegistryError::DuplicateName("door_old"))
    );
    assert_eq!(
        registry.register(spec("opened"), noop),
        Err(RegistryError::DuplicateName("opened"))
    );
    assert_eq!(
        registry.alias("door", "door", SchemaVersion::new(1, 1)),
        Err(RegistryError::DuplicateName("door"))
    );
    assert_eq!(
        registry.alias("opened", "door", SchemaVersion::new(1, 1)),
        Err(RegistryError::DuplicateName("opened"))
    );
    assert_eq!(
        registry.declare_event("door"),
        Err(RegistryError::DuplicateName("door"))
    );
    assert_eq!(
        registry.declare_event("door_old"),
        Err(RegistryError::DuplicateName("door_old"))
    );
    assert_eq!(
        registry.declare_event("opened"),
        Err(RegistryError::DuplicateName("opened"))
    );
}

#[test]
fn bad_names_refused() {
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    for name in [
        "",
        "Door",
        "door toggle",
        "door-toggle",
        "door!",
        "d\u{e9}oor",
    ] {
        assert_eq!(
            registry.register(spec(name), noop),
            Err(RegistryError::BadName(name)),
            "{name:?}"
        );
        assert_eq!(
            registry.declare_event(name),
            Err(RegistryError::BadName(name)),
            "{name:?}"
        );
    }
    let long: &'static str = Box::leak("a".repeat(65).into_boxed_str());
    assert_eq!(
        registry.register(spec(long), noop),
        Err(RegistryError::BadName(long))
    );
    let exact: &'static str = Box::leak("a".repeat(64).into_boxed_str());
    assert!(registry.register(spec(exact), noop).is_ok());
}

#[test]
fn bad_param_specs_refused() {
    let cases: &[ParamSpec] = &[
        ParamSpec {
            name: "p",
            kind: ParamKind::Int { min: 5, max: 4 },
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Float {
                min: f32::NAN,
                max: 1.0,
            },
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Float {
                min: 0.0,
                max: f32::INFINITY,
            },
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Float { min: 2.0, max: 1.0 },
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Enum(&[]),
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Enum(&["a", "a"]),
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Str { max_len: 0 },
            default: None,
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Int { min: 0, max: 5 },
            default: Some(ParamDefault::Bool(true)),
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Int { min: 0, max: 5 },
            default: Some(ParamDefault::Int(6)),
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Float { min: 0.0, max: 5.0 },
            default: Some(ParamDefault::Float(f32::NAN)),
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Enum(&["a", "b"]),
            default: Some(ParamDefault::Enum(2)),
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Str { max_len: 2 },
            default: Some(ParamDefault::Str("abc")),
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Vec3,
            default: Some(ParamDefault::Vec3([0.0, f32::INFINITY, 0.0])),
        },
        ParamSpec {
            name: "p",
            kind: ParamKind::Bool,
            default: Some(ParamDefault::NoEntity),
        },
        ParamSpec {
            name: "",
            kind: ParamKind::Bool,
            default: None,
        },
    ];
    for param in cases {
        let params: &'static [ParamSpec] = Box::leak(vec![*param].into_boxed_slice());
        let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
        assert_eq!(
            registry.register(
                ActionSpec {
                    name: "act",
                    params,
                    blocking: false,
                    doc: ""
                },
                noop
            ),
            Err(RegistryError::BadParam {
                action: "act",
                param: param.name
            }),
            "{param:?}"
        );
    }
}

#[test]
fn duplicate_param_names_refused() {
    const PARAMS: &[ParamSpec] = &[
        ParamSpec {
            name: "speed",
            kind: ParamKind::Bool,
            default: None,
        },
        ParamSpec {
            name: "speed",
            kind: ParamKind::Bool,
            default: None,
        },
    ];
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    assert_eq!(
        registry.register(
            ActionSpec {
                name: "act",
                params: PARAMS,
                blocking: false,
                doc: ""
            },
            noop
        ),
        Err(RegistryError::DuplicateParam {
            action: "act",
            param: "speed"
        })
    );
}

#[test]
fn alias_resolves_with_since_and_unknown_target_refused() {
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 2));
    let id = registry.register(spec("door_toggle"), noop).unwrap();
    registry
        .alias("door_use", "door_toggle", SchemaVersion::new(1, 1))
        .unwrap();
    assert_eq!(
        registry.resolve(b"door_use"),
        Some((id, Some(SchemaVersion::new(1, 1))))
    );
    assert_eq!(
        registry.alias("other_old", "nope", SchemaVersion::new(1, 1)),
        Err(RegistryError::UnknownAliasTarget("nope"))
    );
    // An alias of an alias is not an action either.
    assert_eq!(
        registry.alias("door_older", "door_use", SchemaVersion::new(1, 1)),
        Err(RegistryError::UnknownAliasTarget("door_use"))
    );
}

#[test]
fn resolution_is_exact_and_case_sensitive() {
    let registry = game_registry();
    assert_eq!(registry.resolve(b"Door_Toggle"), None);
    assert_eq!(registry.resolve(b"DOOR_TOGGLE"), None);
    assert_eq!(registry.resolve(b"door_toggle "), None);
    assert_eq!(registry.event(b"Use"), None);
}

struct StructHandler;
impl ActionHandler<FakeGame> for StructHandler {
    fn invoke(&mut self, _: &mut FakeGame, _: &mut Invocation<'_>) -> StepOutcome {
        StepOutcome::Done
    }
}

#[test]
fn closures_and_handler_types_both_register() {
    // Invocation through the runtime is slice 8b; here both handler
    // shapes register and the loaded map resolves their actions.
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    registry.register(spec("by_closure"), noop).unwrap();
    registry.register(spec("by_struct"), StructHandler).unwrap();
    registry.declare_event("use").unwrap();
    let mut script = map_scripting::AuthoredScript::new();
    for name in ["by_closure", "by_struct"] {
        script.sequences.push(map_scripting::AuthoredSequence {
            name: name.into(),
            on_busy: Default::default(),
            steps: vec![map_scripting::AuthoredStep {
                op: map_scripting::AuthoredOp::Call {
                    action: name.into(),
                    args: vec![],
                },
                origin: map_scripting::Origin::Game,
            }],
            origin: map_scripting::Origin::Game,
        });
    }
    let (scripting, _) = map_scripting::MapScripting::load(
        &registry,
        &script,
        map_scripting::LoadPolicy::Strict,
        map_scripting::RuntimeLimits::DEFAULT,
    )
    .unwrap();
    assert!(scripting.sequence(b"by_closure").is_some());
    assert!(scripting.sequence(b"by_struct").is_some());
}

#[test]
fn registry_exposes_no_builtin_actions() {
    let registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    assert_eq!(registry.action_count(), 0);
    assert_eq!(registry.event_count(), 0);
    let catalog = registry.export_catalog();
    assert!(catalog.actions.is_empty());
    assert!(catalog.events.is_empty());
    assert!(catalog.aliases.is_empty());
}
