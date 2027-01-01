//! Load-time compilation and validation (slice 8a).

mod common;

use common::{COMPANION, STOCK_LUMP, ent, game_registry, stock_script};
use map_scripting::json::JsonLimits;
use map_scripting::{
    AuthoredArg, AuthoredHandler, AuthoredOp, AuthoredScript, AuthoredSequence, AuthoredStep,
    AuthoredTarget, DiagnosticKind, EntityBinding, LoadError, LoadPolicy, LoadReport, MapScripting,
    OnBusy, OnFail, Origin, Pred, RegOp, RegisterDecl, RegisterKind, RuntimeLimits, SchemaVersion,
    Scope, Severity, companion_path,
};
use std::borrow::Cow;

fn step(op: AuthoredOp<'static>) -> AuthoredStep<'static> {
    AuthoredStep {
        op,
        origin: Origin::Game,
    }
}

fn seq(name: &'static str, steps: Vec<AuthoredStep<'static>>) -> AuthoredSequence<'static> {
    AuthoredSequence {
        name: Cow::Borrowed(name),
        on_busy: OnBusy::Parallel,
        steps,
        origin: Origin::Game,
    }
}

fn call(
    action: &'static str,
    args: Vec<(&'static str, AuthoredArg<'static>)>,
) -> AuthoredStep<'static> {
    step(AuthoredOp::Call {
        action: Cow::Borrowed(action),
        args: args
            .into_iter()
            .map(|(k, v)| (Cow::Borrowed(k), v))
            .collect(),
    })
}

fn load(
    script: &AuthoredScript<'_>,
    policy: LoadPolicy,
) -> Result<(MapScripting, LoadReport), LoadError> {
    MapScripting::load(&game_registry(), script, policy, RuntimeLimits::DEFAULT)
}

fn kinds(report: &LoadReport) -> Vec<&DiagnosticKind> {
    report.diagnostics.iter().map(|d| &d.kind).collect()
}

#[test]
fn lump_pairs_yield_bindings_with_offsets() {
    let mut bindings = Vec::new();
    for record in world_entities::parse_entity_lump(STOCK_LUMP) {
        let record = record.unwrap();
        let binding = EntityBinding::from_pairs(
            ent(record.index() as i32),
            record.index(),
            record.byte_offset(),
            record.pairs().map(|(k, v)| (k, v.as_bytes())),
        )
        .unwrap();
        bindings.push((record.byte_offset(), binding));
    }
    let (offset, door) = &bindings[4];
    assert_eq!(door.targetnames, vec![Cow::Borrowed("gate")]);
    assert_eq!(door.scriptname.as_deref(), Some("gate_left"));
    assert_eq!(door.handlers.len(), 1);
    assert_eq!(door.handlers[0].event, "opened");
    assert_eq!(door.handlers[0].sequence, "gate_opened");
    assert_eq!(
        door.handlers[0].origin,
        Origin::Lump {
            entity_index: 4,
            byte_offset: *offset
        }
    );
    assert_eq!(bindings[1].1.target.as_deref(), Some("relay1"));
    assert_eq!(bindings[6].1.targetnames, vec![Cow::Borrowed("pick")]);
}

#[test]
fn lump_keys_case_insensitive_last_target_wins() {
    let pairs: Vec<(&[u8], &[u8])> = vec![
        (b"TARGETNAME", b"gate"),
        (b"Target", b"first"),
        (b"target", b"second"),
        (b"SCRIPTNAME", b"gate_left"),
        (b"scriptname", b"gate_right"),
        (b"ON_OPENED", b"seq_a"),
        (b"on_opened", b"seq_b"),
        (b"classname", b"func_door"),
    ];
    let binding = EntityBinding::from_pairs(ent(3), 3, 40, pairs).unwrap();
    assert_eq!(binding.targetnames, vec![Cow::Borrowed("gate")]);
    assert_eq!(binding.target.as_deref(), Some("second"));
    assert_eq!(binding.scriptname.as_deref(), Some("gate_right"));
    assert_eq!(binding.handlers.len(), 2);
    assert_eq!(binding.handlers[0].sequence, "seq_a");
    assert_eq!(binding.handlers[1].sequence, "seq_b");
    assert!(binding.handlers.iter().all(|h| h.event == "opened"));
    let bad: Vec<(&[u8], &[u8])> = vec![(b"targetname", b"\xff")];
    let err = EntityBinding::from_pairs(ent(3), 3, 40, bad).unwrap_err();
    assert_eq!(err.severity, Severity::Error);
    assert_eq!(err.kind, DiagnosticKind::NotUtf8);
    assert_eq!(
        err.origin,
        Origin::Lump {
            entity_index: 3,
            byte_offset: 40
        }
    );
}

#[test]
fn companion_parses_every_step_kind() {
    let mut script = AuthoredScript::new();
    script
        .add_companion(COMPANION, JsonLimits::DEFAULT)
        .unwrap();
    assert_eq!(script.requires, Some(SchemaVersion::new(1, 0)));
    assert_eq!(script.registers.len(), 2);
    assert_eq!(script.registers[0].name, "stage");
    assert_eq!(script.registers[0].scope, Scope::Global);
    assert_eq!(
        script.registers[0].kind,
        RegisterKind::Int { min: 0, max: 3 }
    );
    assert_eq!(script.registers[1].name, "flags");
    assert_eq!(script.registers[1].scope, Scope::Subject);
    assert_eq!(script.registers[1].kind, RegisterKind::Bits);
    let gate = &script.sequences[0];
    assert_eq!(gate.name, "gate_opened");
    assert_eq!(gate.on_busy, OnBusy::Ignore);
    let ops: Vec<&str> = gate
        .steps
        .iter()
        .map(|s| match &s.op {
            AuthoredOp::Call { .. } => "call",
            AuthoredOp::WaitMs(_) => "wait_ms",
            AuthoredOp::WaitRange { .. } => "wait_range",
            AuthoredOp::WaitStock { .. } => "wait_stock",
            AuthoredOp::Emit { .. } => "emit",
            AuthoredOp::Reg { .. } => "reg",
            AuthoredOp::Guard { .. } => "guard",
            AuthoredOp::BranchIf { .. } => "branch_if",
            AuthoredOp::WaitWhile { .. } => "wait_while",
            AuthoredOp::Label(_) => "label",
            AuthoredOp::Halt => "halt",
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            "call",
            "reg",
            "guard",
            "wait_ms",
            "emit",
            "guard",
            "call",
            "wait_while",
            "branch_if",
            "wait_range",
            "label",
            "halt"
        ]
    );
    assert!(matches!(
        script.sequences[1].steps[0].op,
        AuthoredOp::WaitStock { .. }
    ));
    assert_eq!(script.named_bindings.len(), 2);
    assert_eq!(script.named_bindings[0].0.as_deref(), Some("gate_left"));
    assert_eq!(script.named_bindings[1].0, None);
}

#[test]
fn companion_shape_errors_point_at_the_value() {
    let mut script = AuthoredScript::new();
    let err = script
        .add_companion(br#"{"format":2}"#, JsonLimits::DEFAULT)
        .unwrap_err();
    assert_eq!(err.kind, DiagnosticKind::UnknownFormat);
    assert_eq!(err.origin, Origin::Companion { byte_offset: 10 });

    let doc = br#"{"format":1,"bogus":true}"#;
    let err = script.add_companion(doc, JsonLimits::DEFAULT).unwrap_err();
    assert!(matches!(err.kind, DiagnosticKind::Shape(_)));
    assert_eq!(
        err.origin,
        Origin::Companion {
            byte_offset: doc.windows(7).position(|w| w == b"\"bogus\"").unwrap()
        }
    );

    // A string wait_ms, a missing steps, an unknown step key, two
    // primary keys, a halt that is not true: Shape, and atomic.
    for doc in [
        &br#"{"format":1,"sequences":[{"name":"s","steps":[{"wait_ms":"soon"}]}]}"#[..],
        &br#"{"format":1,"sequences":[{"name":"s"}]}"#[..],
        &br#"{"format":1,"sequences":[{"name":"s","steps":[{"frobnicate":1}]}]}"#[..],
        &br#"{"format":1,"sequences":[{"name":"s","steps":[{"wait_ms":1,"halt":true}]}]}"#[..],
        &br#"{"format":1,"sequences":[{"name":"s","steps":[{"halt":false}]}]}"#[..],
        &br#"{"format":1,"sequences":[{"name":"s","steps":[{"emit":"use"}]}]}"#[..],
        &br#"{"format":1,"sequences":[{"name":"s","steps":[{"reg":"r","set":1,"add":2}]}]}"#[..],
    ] {
        let mut script = AuthoredScript::new();
        let err = script.add_companion(doc, JsonLimits::DEFAULT).unwrap_err();
        assert!(matches!(err.kind, DiagnosticKind::Shape(_)), "{err:?}");
        assert!(script.sequences.is_empty());
    }
}

#[test]
fn strict_rejects_any_error_with_full_report() {
    let mut script = AuthoredScript::new();
    for _ in 0..2 {
        script.registers.push(RegisterDecl {
            name: "stage".into(),
            scope: Scope::Global,
            kind: RegisterKind::Int { min: 0, max: 3 },
            initial: 0,
            origin: Origin::Game,
        });
    }
    script
        .sequences
        .push(seq("bad", vec![call("nope", vec![])]));
    script.bindings.push(EntityBinding {
        entity: ent(1),
        targetnames: vec![],
        target: None,
        scriptname: None,
        handlers: vec![AuthoredHandler {
            event: "use".into(),
            sequence: "missing".into(),
            origin: Origin::Game,
        }],
        origin: Origin::Game,
    });
    let Err(LoadError::Rejected(report)) = load(&script, LoadPolicy::Strict) else {
        panic!("strict load must reject")
    };
    assert_eq!(
        kinds(&report),
        vec![
            &DiagnosticKind::DuplicateRegister,
            &DiagnosticKind::UnknownAction,
            &DiagnosticKind::UnknownSequence,
        ]
    );
    assert_eq!(report.dropped_registers, 1);
    assert_eq!(report.dropped_sequences, 1);
    assert_eq!(report.dropped_handlers, 1);
}

#[test]
fn lenient_drops_whole_sequence_never_a_step() {
    let mut script = AuthoredScript::new();
    script.sequences.push(seq(
        "bad",
        vec![
            call("ping", vec![]),
            call("ping", vec![]),
            call("nope", vec![]),
        ],
    ));
    script
        .sequences
        .push(seq("good", vec![call("ping", vec![])]));
    script.bindings.push(EntityBinding {
        entity: ent(1),
        targetnames: vec!["door".into()],
        target: None,
        scriptname: None,
        handlers: vec![
            AuthoredHandler {
                event: "use".into(),
                sequence: "bad".into(),
                origin: Origin::Game,
            },
            AuthoredHandler {
                event: "trigger".into(),
                sequence: "good".into(),
                origin: Origin::Game,
            },
        ],
        origin: Origin::Game,
    });
    let (scripting, report) = load(&script, LoadPolicy::Lenient).unwrap();
    assert!(scripting.sequence(b"bad").is_none());
    assert!(scripting.sequence(b"good").is_some());
    assert_eq!(report.dropped_sequences, 1);
    assert_eq!(report.dropped_handlers, 1);
    assert_eq!(kinds(&report), vec![&DiagnosticKind::UnknownAction]);
}

#[test]
fn warnings_load_under_strict() {
    let mut registry = game_registry();
    registry
        .alias("door_use", "door_toggle", SchemaVersion::new(1, 1))
        .unwrap();
    let mut script = AuthoredScript::new();
    script.sequences.push(seq(
        "warns",
        vec![call(
            "door_use",
            vec![
                ("count", AuthoredArg::Int(1)),
                ("bogus", AuthoredArg::Int(2)),
            ],
        )],
    ));
    script.bindings.push(EntityBinding {
        entity: ent(1),
        targetnames: vec![],
        target: Some("nowhere".into()),
        scriptname: None,
        handlers: vec![],
        origin: Origin::Game,
    });
    let (_, report) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .expect("warnings load under Strict");
    assert_eq!(report.errors().count(), 0);
    assert!(kinds(&report).contains(&&DiagnosticKind::DeprecatedAlias {
        since: SchemaVersion::new(1, 1)
    }));
    assert!(kinds(&report).contains(&&DiagnosticKind::UnknownParam));
    assert!(kinds(&report).contains(&&DiagnosticKind::EmptyGroup));
}

#[test]
fn arguments_checked_against_schema() {
    let cases: Vec<(AuthoredStep<'static>, DiagnosticKind)> = vec![
        (call("nope", vec![]), DiagnosticKind::UnknownAction),
        (
            call("announce", vec![]),
            DiagnosticKind::MissingParam("msg"),
        ),
        (
            call("door_toggle", vec![("count", AuthoredArg::Bool(true))]),
            DiagnosticKind::WrongKind("count"),
        ),
        (
            call("door_toggle", vec![("count", AuthoredArg::Int(6))]),
            DiagnosticKind::OutOfRange("count"),
        ),
        (
            call("door_move", vec![("speed", AuthoredArg::Float(2001.0))]),
            DiagnosticKind::OutOfRange("speed"),
        ),
        (
            call(
                "door_move",
                vec![("speed", AuthoredArg::Float(f32::INFINITY))],
            ),
            DiagnosticKind::OutOfRange("speed"),
        ),
        (
            call(
                "announce",
                vec![
                    ("msg", AuthoredArg::Text("hi".into())),
                    ("team", AuthoredArg::Text("green".into())),
                ],
            ),
            DiagnosticKind::OutOfRange("team"),
        ),
        (
            call(
                "award_score",
                vec![("label", AuthoredArg::Text("0123456789abcdefg".into()))],
            ),
            DiagnosticKind::OutOfRange("label"),
        ),
        (
            call(
                "award_score",
                vec![("at", AuthoredArg::Vec3([0.0, f32::NAN, 0.0]))],
            ),
            DiagnosticKind::OutOfRange("at"),
        ),
        (
            call(
                "award_score",
                vec![
                    ("amount", AuthoredArg::Int(1)),
                    ("amount", AuthoredArg::Int(2)),
                ],
            ),
            DiagnosticKind::WrongKind("amount"),
        ),
    ];
    for (bad_step, want) in cases {
        let mut script = AuthoredScript::new();
        script.sequences.push(seq("s", vec![bad_step]));
        let (_, report) = load(&script, LoadPolicy::Lenient).unwrap();
        assert_eq!(kinds(&report), vec![&want], "{want:?}");
        assert_eq!(report.dropped_sequences, 1);
    }
    // An int where a float belongs converts.
    let mut script = AuthoredScript::new();
    script.sequences.push(seq(
        "s",
        vec![call("door_move", vec![("speed", AuthoredArg::Int(250))])],
    ));
    let (_, report) = load(&script, LoadPolicy::Strict).unwrap();
    assert_eq!(report.errors().count(), 0);
}

#[test]
fn register_ops_checked_against_kind_and_bounds() {
    let decls = |script: &mut AuthoredScript<'static>| {
        script.registers.push(RegisterDecl {
            name: "stage".into(),
            scope: Scope::Global,
            kind: RegisterKind::Int { min: 0, max: 3 },
            initial: 0,
            origin: Origin::Game,
        });
        script.registers.push(RegisterDecl {
            name: "flags".into(),
            scope: Scope::Subject,
            kind: RegisterKind::Bits,
            initial: 0,
            origin: Origin::Game,
        });
    };
    let reg = |scope: Scope, name: &'static str, op: RegOp| {
        step(AuthoredOp::Reg {
            scope,
            reg: Cow::Borrowed(name),
            op,
        })
    };
    let cases: Vec<(AuthoredStep<'static>, DiagnosticKind)> = vec![
        (
            reg(Scope::Subject, "flags", RegOp::Add(1)),
            DiagnosticKind::BadRegisterOp,
        ),
        (
            reg(Scope::Subject, "flags", RegOp::SetBit(32)),
            DiagnosticKind::BadRegisterOp,
        ),
        (
            reg(Scope::Global, "stage", RegOp::SetBit(1)),
            DiagnosticKind::BadRegisterOp,
        ),
        (
            reg(Scope::Global, "stage", RegOp::Set(4)),
            DiagnosticKind::BadRegisterOp,
        ),
        (
            reg(Scope::Global, "nope", RegOp::Set(1)),
            DiagnosticKind::UnknownRegister,
        ),
        (
            reg(Scope::Subject, "stage", RegOp::Set(1)),
            DiagnosticKind::BadRegisterOp,
        ),
        (
            step(AuthoredOp::Guard {
                scope: Scope::Subject,
                reg: "flags".into(),
                pred: Pred::Lt(2),
                on_fail: OnFail::Abort,
            }),
            DiagnosticKind::BadRegisterOp,
        ),
        (
            step(AuthoredOp::Guard {
                scope: Scope::Global,
                reg: "stage".into(),
                pred: Pred::Ge(4),
                on_fail: OnFail::Abort,
            }),
            DiagnosticKind::BadRegisterOp,
        ),
    ];
    for (bad_step, want) in cases {
        let mut script = AuthoredScript::new();
        decls(&mut script);
        script.sequences.push(seq("s", vec![bad_step]));
        let (_, report) = load(&script, LoadPolicy::Lenient).unwrap();
        assert_eq!(kinds(&report), vec![&want], "{want:?}");
    }
    // Duplicate declaration and an out-of-bounds initial value.
    let mut script = AuthoredScript::new();
    decls(&mut script);
    decls(&mut script);
    let (_, report) = load(&script, LoadPolicy::Lenient).unwrap();
    assert_eq!(
        kinds(&report),
        vec![
            &DiagnosticKind::DuplicateRegister,
            &DiagnosticKind::DuplicateRegister
        ]
    );
    let mut script = AuthoredScript::new();
    script.registers.push(RegisterDecl {
        name: "stage".into(),
        scope: Scope::Global,
        kind: RegisterKind::Int { min: 0, max: 3 },
        initial: 9,
        origin: Origin::Game,
    });
    let (scripting, report) = load(&script, LoadPolicy::Lenient).unwrap();
    assert_eq!(kinds(&report), vec![&DiagnosticKind::BadRegisterOp]);
    assert_eq!(report.dropped_registers, 1);
    assert!(scripting.register(b"stage").is_none());
}

#[test]
fn labels_resolve_forward_only() {
    let stage = |script: &mut AuthoredScript<'static>| {
        script.registers.push(RegisterDecl {
            name: "stage".into(),
            scope: Scope::Global,
            kind: RegisterKind::Int { min: 0, max: 3 },
            initial: 0,
            origin: Origin::Game,
        });
    };
    let branch = |to: &'static str| {
        step(AuthoredOp::BranchIf {
            scope: Scope::Global,
            reg: "stage".into(),
            pred: Pred::Eq(3),
            to: Cow::Borrowed(to),
        })
    };
    let mut script = AuthoredScript::new();
    stage(&mut script);
    script.sequences.push(seq(
        "fwd",
        vec![
            branch("done"),
            call("ping", vec![]),
            step(AuthoredOp::Label("done".into())),
            step(AuthoredOp::Halt),
        ],
    ));
    let (_, report) = load(&script, LoadPolicy::Strict).unwrap();
    assert_eq!(report.errors().count(), 0);

    for (steps, want) in [
        (
            vec![
                step(AuthoredOp::Label("top".into())),
                call("ping", vec![]),
                branch("top"),
            ],
            DiagnosticKind::BackwardBranch,
        ),
        (vec![branch("nowhere")], DiagnosticKind::UnknownLabel),
        (
            vec![
                step(AuthoredOp::Label("x".into())),
                step(AuthoredOp::Label("x".into())),
            ],
            DiagnosticKind::DuplicateLabel,
        ),
    ] {
        let mut script = AuthoredScript::new();
        stage(&mut script);
        script.sequences.push(seq("s", steps));
        let (_, report) = load(&script, LoadPolicy::Lenient).unwrap();
        assert_eq!(kinds(&report), vec![&want], "{want:?}");
    }
}

#[test]
fn negative_wait_and_bad_range_refused() {
    for (bad_step, want) in [
        (step(AuthoredOp::WaitMs(-1)), DiagnosticKind::NegativeWait),
        (
            step(AuthoredOp::WaitRange {
                min_ms: 5,
                max_ms: 1,
            }),
            DiagnosticKind::NegativeWait,
        ),
        (
            step(AuthoredOp::WaitRange {
                min_ms: -1,
                max_ms: 100,
            }),
            DiagnosticKind::NegativeWait,
        ),
        (
            step(AuthoredOp::WaitStock {
                wait_s: f32::NAN,
                random_s: 0.0,
            }),
            DiagnosticKind::OutOfRange("wait_stock"),
        ),
    ] {
        let mut script = AuthoredScript::new();
        script.sequences.push(seq("s", vec![bad_step]));
        let (_, report) = load(&script, LoadPolicy::Lenient).unwrap();
        assert_eq!(kinds(&report), vec![&want], "{want:?}");
    }
    let mut script = AuthoredScript::new();
    script.sequences.push(seq(
        "s",
        vec![
            step(AuthoredOp::WaitRange {
                min_ms: 3,
                max_ms: 3,
            }),
            step(AuthoredOp::WaitStock {
                wait_s: 1.0,
                random_s: -99.0,
            }),
            step(AuthoredOp::WaitMs(0)),
        ],
    ));
    let (_, report) = load(&script, LoadPolicy::Strict).unwrap();
    assert_eq!(report.errors().count(), 0);
}

#[test]
fn version_gate_uses_accepts() {
    for (requires, ok) in [
        (SchemaVersion::new(1, 0), true),
        (SchemaVersion::new(1, 2), true),
        (SchemaVersion::new(1, 3), false),
        (SchemaVersion::new(2, 0), false),
        (SchemaVersion::new(0, 1), false),
    ] {
        let mut script = AuthoredScript::new();
        script.requires = Some(requires);
        script.sequences.push(seq("s", vec![call("ping", vec![])]));
        let result = load(&script, LoadPolicy::Strict);
        assert_eq!(result.is_ok(), ok, "{requires:?}");
        if !ok {
            let Err(LoadError::Rejected(report)) = result else {
                panic!("strict load must reject")
            };
            assert_eq!(
                kinds(&report),
                vec![&DiagnosticKind::VersionRejected {
                    map: requires,
                    game: SchemaVersion::new(1, 2)
                }]
            );
            let (scripting, report) = load(&script, LoadPolicy::Lenient).unwrap();
            assert!(scripting.sequence(b"s").is_some());
            assert_eq!(report.errors().count(), 1);
        }
    }
    // Lump-only scripts have no requirement.
    let mut script = AuthoredScript::new();
    script.sequences.push(seq("s", vec![call("ping", vec![])]));
    assert!(load(&script, LoadPolicy::Strict).is_ok());
}

#[test]
fn names_resolve_once_to_dense_ids() {
    let mut script = AuthoredScript::new();
    script.sequences.push(seq("s", vec![call("ping", vec![])]));
    script.registers.push(RegisterDecl {
        name: "stage".into(),
        scope: Scope::Global,
        kind: RegisterKind::Int { min: 0, max: 3 },
        initial: 0,
        origin: Origin::Game,
    });
    for (entity, targetname, scriptname) in [
        (9, "GATE", None),
        (4, "gate", Some("gate_left")),
        (7, "lights", None),
    ] {
        script.bindings.push(EntityBinding {
            entity: ent(entity),
            targetnames: vec![Cow::Borrowed(targetname)],
            target: None,
            scriptname: scriptname.map(Cow::Borrowed),
            handlers: vec![],
            origin: Origin::Game,
        });
    }
    let handler = |sequence: &'static str| AuthoredHandler {
        event: "use".into(),
        sequence: Cow::Borrowed(sequence),
        origin: Origin::Game,
    };
    script
        .named_bindings
        .push((Some("gate_left".into()), vec![handler("s")]));
    script
        .named_bindings
        .push((Some("gate".into()), vec![handler("s")]));
    script
        .named_bindings
        .push((Some("missing".into()), vec![handler("s")]));
    let (scripting, report) = load(&script, LoadPolicy::Lenient).unwrap();
    assert_eq!(kinds(&report), vec![&DiagnosticKind::UnknownEntityName]);
    assert_eq!(report.dropped_handlers, 1);
    let gate = scripting.group(b"gate").unwrap();
    assert_eq!(scripting.group(b"GATE"), Some(gate));
    assert_eq!(scripting.members(gate), &[ent(4), ent(9)]);
    assert!(scripting.sequence(b"s").is_some());
    assert!(scripting.register(b"stage").is_some());
}

#[test]
fn limits_enforced_at_load() {
    let base = RuntimeLimits::DEFAULT;
    let check = |script: &AuthoredScript<'_>, limits: RuntimeLimits, want: &'static str| {
        let (_, report) =
            MapScripting::load(&game_registry(), script, LoadPolicy::Lenient, limits).unwrap();
        assert!(
            kinds(&report).contains(&&DiagnosticKind::LimitExceeded(want)),
            "{want}: {report:?}"
        );
    };
    let mut script = AuthoredScript::new();
    script.sequences.push(seq("a", vec![call("ping", vec![])]));
    script.sequences.push(seq("b", vec![call("ping", vec![])]));
    check(
        &script,
        RuntimeLimits {
            max_sequences: 1,
            ..base
        },
        "max_sequences",
    );
    check(
        &script,
        RuntimeLimits {
            max_steps: 1,
            ..base
        },
        "max_steps",
    );
    let mut script = AuthoredScript::new();
    for name in ["a", "b"] {
        script.registers.push(RegisterDecl {
            name: Cow::Borrowed(name),
            scope: Scope::Global,
            kind: RegisterKind::Bits,
            initial: 0,
            origin: Origin::Game,
        });
    }
    check(
        &script,
        RuntimeLimits {
            max_registers: 1,
            ..base
        },
        "max_registers",
    );
    let mut script = AuthoredScript::new();
    script.sequences.push(seq("s", vec![call("ping", vec![])]));
    script.bindings.push(EntityBinding {
        entity: ent(1),
        targetnames: vec![],
        target: None,
        scriptname: None,
        handlers: vec![
            AuthoredHandler {
                event: "use".into(),
                sequence: "s".into(),
                origin: Origin::Game,
            },
            AuthoredHandler {
                event: "trigger".into(),
                sequence: "s".into(),
                origin: Origin::Game,
            },
        ],
        origin: Origin::Game,
    });
    check(
        &script,
        RuntimeLimits {
            max_bindings: 1,
            ..base
        },
        "max_bindings",
    );
    let mut script = AuthoredScript::new();
    for (entity, name) in [(1, "a"), (2, "b")] {
        script.bindings.push(EntityBinding {
            entity: ent(entity),
            targetnames: vec![Cow::Borrowed(name)],
            target: None,
            scriptname: None,
            handlers: vec![],
            origin: Origin::Game,
        });
    }
    check(
        &script,
        RuntimeLimits {
            max_groups: 1,
            ..base
        },
        "max_groups",
    );
    let mut script = AuthoredScript::new();
    script
        .sequences
        .push(seq("a_long_sequence_name", vec![call("ping", vec![])]));
    check(
        &script,
        RuntimeLimits {
            max_string_bytes: 4,
            ..base
        },
        "max_string_bytes",
    );
}

#[test]
fn zero_delay_cycle_detected() {
    let relay = |entity: i32, name: &'static str, target: &'static str, wait: bool| {
        let mut steps = Vec::new();
        if wait {
            steps.push(step(AuthoredOp::WaitMs(100)));
        }
        steps.push(step(AuthoredOp::Emit {
            to: AuthoredTarget::Targets,
            event: "use".into(),
            pick_one: false,
        }));
        (
            seq(name, steps),
            EntityBinding {
                entity: ent(entity),
                targetnames: vec![Cow::Borrowed(name)],
                target: Some(Cow::Borrowed(target)),
                scriptname: None,
                handlers: vec![AuthoredHandler {
                    event: "use".into(),
                    sequence: Cow::Borrowed(name),
                    origin: Origin::Game,
                }],
                origin: Origin::Game,
            },
        )
    };
    let mut script = AuthoredScript::new();
    for (sequence, binding) in [
        relay(1, "loop_a", "loop_b", false),
        relay(2, "loop_b", "loop_a", false),
    ] {
        script.sequences.push(sequence);
        script.bindings.push(binding);
    }
    let (_, report) = load(&script, LoadPolicy::Strict).expect("a cycle is a warning");
    assert_eq!(
        kinds(&report),
        vec![&DiagnosticKind::ZeroDelayCycle(vec![
            "loop_a".to_string(),
            "loop_b".to_string()
        ])]
    );

    let mut script = AuthoredScript::new();
    for (sequence, binding) in [
        relay(1, "loop_a", "loop_b", true),
        relay(2, "loop_b", "loop_a", false),
    ] {
        script.sequences.push(sequence);
        script.bindings.push(binding);
    }
    let (_, report) = load(&script, LoadPolicy::Strict).unwrap();
    assert_eq!(report.diagnostics.len(), 0);
}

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
fn companion_from_vfs_path() {
    assert_eq!(companion_path("q3dm17"), "maps/q3dm17.script.json");
    let mut vfs = FakeVfs {
        files: vec![(companion_path("fixture"), COMPANION.to_vec())],
    };
    let bytes = contracts::Vfs::read(&mut vfs, companion_path("fixture").as_bytes())
        .expect("companion in the fake pack");
    let mut script = common::stock_bindings();
    script.add_companion(&bytes, JsonLimits::DEFAULT).unwrap();
    let (scripting, report) = load(&script, LoadPolicy::Strict).unwrap();
    assert_eq!(report.errors().count(), 0);
    assert!(scripting.sequence(b"gate_opened").is_some());
    assert!(contracts::Vfs::read(&mut vfs, companion_path("other").as_bytes()).is_none());
}

#[test]
fn load_copies_everything() {
    let registry = game_registry();
    let scripting = {
        let companion: Vec<u8> = COMPANION.to_vec();
        let mut script = common::stock_bindings();
        script
            .add_companion(&companion, JsonLimits::DEFAULT)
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
    let gate = scripting.group(b"gate").unwrap();
    assert_eq!(scripting.members(gate), &[ent(4), ent(5)]);
    assert!(scripting.sequence(b"gate_opened").is_some());
    assert!(scripting.register(b"stage").is_some());
    assert!(scripting.register(b"flags").is_some());
    // The stock fixture loads with only the two zero-delay cycle
    // warnings (loop_a/loop_b and the narcissus self-relay).
    let (_, report) = load(&stock_script(COMPANION), LoadPolicy::Strict).unwrap();
    assert_eq!(
        kinds(&report),
        vec![
            &DiagnosticKind::ZeroDelayCycle(vec!["stock_10".to_string(), "stock_11".to_string()]),
            &DiagnosticKind::ZeroDelayCycle(vec!["stock_14".to_string()])
        ]
    );
}

#[test]
fn zero_delay_cycle_analysis_is_not_multiplicative() {
    // Regression: cycle analysis once ran per handler context, per
    // pre-wait emit step, per group member, with a linear entity
    // lookup inside, so 1,000 entities in one group each emitting
    // to it 8 times took seconds and extrapolated to hours at the
    // step limit. Indexed, the same shape loads in well under the
    // bound even in a debug build, and still finds the cycle.
    let mut script = AuthoredScript::new();
    let steps: Vec<_> = (0..8)
        .map(|_| {
            step(AuthoredOp::Emit {
                to: AuthoredTarget::Group(Cow::Borrowed("all")),
                event: Cow::Borrowed("use"),
                pick_one: false,
            })
        })
        .collect();
    script.sequences.push(seq("relay", steps));
    for i in 0..1000 {
        script.bindings.push(EntityBinding {
            entity: ent(i),
            targetnames: vec![Cow::Borrowed("all")],
            target: None,
            scriptname: None,
            handlers: vec![AuthoredHandler {
                event: Cow::Borrowed("use"),
                sequence: Cow::Borrowed("relay"),
                origin: Origin::Game,
            }],
            origin: Origin::Game,
        });
    }
    let start = std::time::Instant::now();
    let (_, report) = load(&script, LoadPolicy::Strict).expect("a cycle is a warning");
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "cycle analysis took {:?}",
        start.elapsed()
    );
    assert_eq!(
        kinds(&report),
        vec![&DiagnosticKind::ZeroDelayCycle(vec!["relay".to_string()])]
    );
}

#[test]
fn global_handler_with_entity_registers_warns() {
    let mut script = AuthoredScript::new();
    script.registers.push(RegisterDecl {
        name: "flags".into(),
        scope: Scope::Subject,
        kind: RegisterKind::Bits,
        initial: 0,
        origin: Origin::Game,
    });
    script.sequences.push(seq(
        "s",
        vec![step(AuthoredOp::Reg {
            scope: Scope::Subject,
            reg: Cow::Borrowed("flags"),
            op: RegOp::SetBit(1),
        })],
    ));
    script.named_bindings.push((
        None,
        vec![AuthoredHandler {
            event: Cow::Borrowed("use"),
            sequence: Cow::Borrowed("s"),
            origin: Origin::Game,
        }],
    ));
    let (_, report) = load(&script, LoadPolicy::Strict).expect("a warning loads");
    assert_eq!(
        kinds(&report),
        vec![&DiagnosticKind::EntityRegisterWithoutSubject]
    );
    assert_eq!(report.diagnostics[0].severity, Severity::Warning);
}

#[test]
fn version_rejection_points_at_the_schema_value() {
    let mut script = AuthoredScript::new();
    let companion = br#"{"format":1,"schema":[2,0],"sequences":[]}"#;
    script
        .add_companion(companion, JsonLimits::DEFAULT)
        .unwrap();
    let Err(LoadError::Rejected(report)) = load(&script, LoadPolicy::Strict) else {
        panic!("strict load must reject");
    };
    assert_eq!(report.diagnostics.len(), 1);
    assert_eq!(
        report.diagnostics[0].origin,
        Origin::Companion { byte_offset: 21 }
    );
}

#[test]
fn lump_handler_origins_point_at_their_keys() {
    let binding = EntityBinding::from_pairs_with_offsets(
        ent(3),
        3,
        40,
        [
            (&b"targetname"[..], &b"gate"[..], 41usize),
            (&b"on_use"[..], &b"open"[..], 60usize),
            (&b"on_trigger"[..], &b"close"[..], 80usize),
        ],
    )
    .unwrap();
    assert_eq!(
        binding.origin,
        Origin::Lump {
            entity_index: 3,
            byte_offset: 40
        }
    );
    assert_eq!(
        binding.handlers[0].origin,
        Origin::Lump {
            entity_index: 3,
            byte_offset: 60
        }
    );
    assert_eq!(
        binding.handlers[1].origin,
        Origin::Lump {
            entity_index: 3,
            byte_offset: 80
        }
    );
}
