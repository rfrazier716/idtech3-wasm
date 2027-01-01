//! Named event routing (slice 8b).
//!
//! Oracle: `oracle::use_targets` (`G_UseTargets`/`G_Find`, g_utils.c)
//! and `oracle::pick_target` (`G_PickTarget`).

mod common;

use common::*;
use map_scripting::{
    ActionRegistry, ActionSpec, AuthoredHandler, AuthoredOp, AuthoredTarget, EntityBinding,
    EventTarget, Invocation, OnBusy, Origin, RuntimeLimits, SchemaVersion, ScriptEvent,
    StepOutcome,
};
use std::borrow::Cow;

#[test]
fn targets_fan_out_in_entity_order() {
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "relay",
                OnBusy::Parallel,
                vec![emit_to(AuthoredTarget::Targets, "use")],
            ),
            seq("door", OnBusy::Parallel, vec![call("ping")]),
        ],
        vec![
            binding(1, &[], Some("Gate"), &[("use", "relay")]),
            binding(5, &["GATE"], None, &[("use", "door")]),
            binding(3, &["gate"], None, &[("use", "door")]),
            binding(4, &["other"], None, &[("use", "door")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        Some(ent(9)),
        0,
        &mut rng,
    );
    let mut targetnames = vec![None; 6];
    targetnames[3] = Some("gate");
    targetnames[4] = Some("other");
    targetnames[5] = Some("GATE");
    let expected = oracle::use_targets(&targetnames, 1, "Gate", None);
    let subjects: Vec<_> = game
        .calls
        .iter()
        .map(|c| c.subject.unwrap().get() as usize)
        .collect();
    assert_eq!(subjects, expected);
    assert_eq!(subjects, vec![3, 5]);
}

#[test]
fn self_target_is_skipped() {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    // narcissus (14) targets itself: G_UseTargets prints "Entity used
    // itself" and skips; the relay sequence itself still started.
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(14)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(report.started, 1);
    assert_eq!(report.self_skipped, 1);
    assert!(game.calls.is_empty());
    let mut targetnames = vec![None; 15];
    targetnames[14] = Some("narcissus");
    assert!(oracle::use_targets(&targetnames, 14, "narcissus", None).is_empty());
}

#[test]
fn source_removed_mid_fanout_stops() {
    // Stock: G_UseTargets stops when the source is no longer inuse.
    // Here the first recipient's callback queues a detach of the
    // source; the remaining recipients never start.
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    registry.declare_event("use").unwrap();
    registry
        .register(
            ActionSpec {
                name: "ping",
                params: &[],
                blocking: false,
                doc: "",
            },
            |game: &mut FakeGame, inv: &mut Invocation<'_>| {
                game.calls.push(Call {
                    action: "ping",
                    subject: inv.subject,
                    activator: inv.activator,
                    time_ms: inv.time_ms,
                });
                StepOutcome::Done
            },
        )
        .unwrap();
    registry
        .register(
            ActionSpec {
                name: "kill_source",
                params: &[],
                blocking: false,
                doc: "",
            },
            |_game: &mut FakeGame, inv: &mut Invocation<'_>| {
                inv.commands.detach(ent(1));
                StepOutcome::Done
            },
        )
        .unwrap();
    let (mut registry, mut scripting) = load_with_registry(
        registry,
        vec![
            seq(
                "relay",
                OnBusy::Parallel,
                vec![emit_to(AuthoredTarget::Targets, "use")],
            ),
            seq("first", OnBusy::Parallel, vec![call("kill_source")]),
            seq("door", OnBusy::Parallel, vec![call("ping")]),
        ],
        vec![
            binding(1, &[], Some("gate"), &[("use", "relay")]),
            binding(2, &["gate"], None, &[("use", "first")]),
            binding(3, &["gate"], None, &[("use", "door")]),
            binding(4, &["gate"], None, &[("use", "door")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(report.source_detached, 1);
    assert!(
        game.calls.is_empty(),
        "later recipients started: {:?}",
        game.calls
    );
    let targetnames = [None, None, Some("gate"), Some("gate"), Some("gate")];
    assert_eq!(
        oracle::use_targets(&targetnames, 1, "gate", Some(1)),
        vec![2]
    );
}

#[test]
fn pick_one_matches_g_pick_target() {
    // 40 members: only the first 32 are candidates (stock list cap).
    let mut bindings = vec![binding(1, &[], None, &[("use", "pick")])];
    for i in 0..40i32 {
        bindings.push(binding(10 + i, &["lights"], None, &[("use", "light")]));
    }
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "pick",
                OnBusy::Parallel,
                vec![step(AuthoredOp::Emit {
                    to: AuthoredTarget::Group(Cow::Borrowed("lights")),
                    event: Cow::Borrowed("use"),
                    pick_one: true,
                })],
            ),
            seq("light", OnBusy::Parallel, vec![call("light_toggle")]),
        ],
        bindings,
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 2024 };
    let mut seed = 2024i32;
    let mut targetnames = vec![None; 50];
    for name in targetnames.iter_mut().skip(10) {
        *name = Some("lights");
    }
    for _ in 0..1000 {
        seed = seed.wrapping_mul(69069).wrapping_add(1);
        let expected = oracle::pick_target(&targetnames, "lights", seed & 0x7fff).unwrap() as i32;
        emit(
            &mut scripting,
            &mut registry,
            &mut game,
            EventTarget::Entity(ent(1)),
            "use",
            None,
            0,
            &mut rng,
        );
        assert_eq!(game.calls.last().unwrap().subject, Some(ent(expected)));
    }
    assert_eq!(game.calls.len(), 1000);
}

#[test]
fn pick_one_may_pick_subject() {
    // G_PickTarget does not exclude the source.
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "pick",
                OnBusy::Parallel,
                vec![step(AuthoredOp::Emit {
                    to: AuthoredTarget::Group(Cow::Borrowed("lights")),
                    event: Cow::Borrowed("trigger"),
                    pick_one: true,
                })],
            ),
            seq("light", OnBusy::Parallel, vec![call("light_toggle")]),
        ],
        vec![
            binding(
                1,
                &["lights"],
                None,
                &[("use", "pick"), ("trigger", "light")],
            ),
            binding(2, &["lights"], None, &[("trigger", "light")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = SeqRng {
        draws: vec![0],
        next: 0,
    };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 1);
    assert_eq!(game.calls[0].subject, Some(ent(1)));
}

#[test]
fn group_global_and_entity_targets() {
    let registry = game_registry();
    let mut script = map_scripting::AuthoredScript::new();
    script.sequences = vec![
        seq("ping_seq", OnBusy::Parallel, vec![call("ping")]),
        seq("global_seq", OnBusy::Parallel, vec![call("light_toggle")]),
    ];
    script.bindings = vec![
        binding(2, &["gate"], None, &[("use", "ping_seq")]),
        binding(3, &["gate"], None, &[("use", "ping_seq")]),
    ];
    script.named_bindings = vec![(
        None,
        vec![AuthoredHandler {
            event: Cow::Borrowed("round_begin"),
            sequence: Cow::Borrowed("global_seq"),
            origin: Origin::Companion { byte_offset: 0 },
        }],
    )];
    let (mut scripting, report) = map_scripting::MapScripting::load(
        &registry,
        &script,
        map_scripting::LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(report.errors().count(), 0, "{report:?}");
    let mut registry = registry;
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let gate = scripting.group(b"GATE").unwrap();
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Group(gate),
        "use",
        None,
        0,
        &mut rng,
    );
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Global,
        "round_begin",
        None,
        0,
        &mut rng,
    );
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(3)),
        "use",
        None,
        0,
        &mut rng,
    );
    let actions: Vec<_> = game
        .calls
        .iter()
        .map(|c| (c.action, c.subject.map(|e| e.get())))
        .collect();
    assert_eq!(
        actions,
        vec![
            ("ping", Some(2)),
            ("ping", Some(3)),
            ("light_toggle", None),
            ("ping", Some(3)),
        ]
    );
}

#[test]
fn lump_handler_runs_before_companion() {
    // The lump on_<event> handler and a named companion binding both
    // answer `opened` on the door; lump order comes first.
    let registry = game_registry();
    let mut script = map_scripting::AuthoredScript::new();
    script.sequences = vec![
        seq("announce", OnBusy::Parallel, vec![call("light_toggle")]),
        seq("ping_seq", OnBusy::Parallel, vec![call("ping")]),
    ];
    script.bindings = vec![
        EntityBinding::from_pairs(
            ent(4),
            4,
            0,
            [
                (b"classname".as_slice(), b"func_door".as_slice()),
                (b"scriptname".as_slice(), b"door1".as_slice()),
                (b"on_opened".as_slice(), b"ping_seq".as_slice()),
            ],
        )
        .unwrap(),
    ];
    script.named_bindings = vec![(
        Some(Cow::Borrowed("door1")),
        vec![AuthoredHandler {
            event: Cow::Borrowed("opened"),
            sequence: Cow::Borrowed("announce"),
            origin: Origin::Companion { byte_offset: 0 },
        }],
    )];
    let (mut scripting, report) = map_scripting::MapScripting::load(
        &registry,
        &script,
        map_scripting::LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(report.errors().count(), 0, "{report:?}");
    let mut registry = registry;
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(4)),
        "opened",
        None,
        0,
        &mut rng,
    );
    let actions: Vec<_> = game.calls.iter().map(|c| c.action).collect();
    assert_eq!(actions, vec!["ping", "light_toggle"]);
}

#[test]
fn unhandled_event_starts_nothing() {
    let (mut registry, mut scripting) = load_stock();
    registry.declare_event("no_such_event").unwrap();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(4)),
        "no_such_event",
        None,
        0,
        &mut rng,
    );
    assert_eq!(report.started, 0);
    assert!(game.calls.is_empty());
    assert_eq!(scripting.active(), 0);
}

#[test]
fn dispatch_is_synchronous_until_yield() {
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "outer",
                OnBusy::Parallel,
                vec![
                    call("ping"),
                    emit_to(AuthoredTarget::Group(Cow::Borrowed("lights")), "use"),
                    call("ping"),
                ],
            ),
            seq("light", OnBusy::Parallel, vec![call("light_toggle")]),
        ],
        vec![
            binding(1, &[], None, &[("use", "outer")]),
            binding(2, &["lights"], None, &[("use", "light")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        0,
        &mut rng,
    );
    let actions: Vec<_> = game.calls.iter().map(|c| c.action).collect();
    assert_eq!(actions, vec!["ping", "light_toggle", "ping"]);
}

#[test]
fn recursion_depth_caps_cycles() {
    for depth in [1u8, 16, 255] {
        let limits = RuntimeLimits {
            max_recursion_depth: depth,
            max_dispatch_per_emit: 4096,
            max_steps_per_emit: 100_000,
            ..RuntimeLimits::DEFAULT
        };
        let (mut registry, mut scripting) = load_stock_limits(limits);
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
        assert_eq!(report.started, u32::from(depth), "depth {depth}");
        assert_eq!(report.depth_capped, 1, "depth {depth}");
    }
    // Depth 0 caps the top-level emit itself.
    let limits = RuntimeLimits {
        max_recursion_depth: 0,
        ..RuntimeLimits::DEFAULT
    };
    let (mut registry, mut scripting) = load_stock_limits(limits);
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
    assert_eq!(report.started, 0);
    assert_eq!(report.depth_capped, 1);
}

#[test]
fn dispatch_cap_bounds_wide_fanout() {
    let limits = RuntimeLimits {
        max_dispatch_per_emit: 8,
        ..RuntimeLimits::DEFAULT
    };
    let mut bindings = vec![binding(1, &[], Some("all"), &[("use", "relay")])];
    for i in 0..64i32 {
        bindings.push(binding(10 + i, &["all"], None, &[("use", "door")]));
    }
    let (mut registry, mut scripting) = load_custom_limits(
        vec![
            seq(
                "relay",
                OnBusy::Parallel,
                vec![emit_to(AuthoredTarget::Targets, "use")],
            ),
            seq("door", OnBusy::Parallel, vec![call("ping")]),
        ],
        bindings,
        limits,
        vec![],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(report.started, 8);
    assert_eq!(report.dispatch_capped, 57);
    assert_eq!(game.calls.len(), 7);
}

#[test]
fn activator_is_carried_through() {
    // trigger -> relay -> delay -> door: the player who touched the
    // trigger is the activator at every hop, including after the
    // delay wait.
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame {
        door_travel_ticks: 0,
        ..FakeGame::default()
    };
    let mut rng = StockRand { seed: 99 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "trigger",
        Some(ent(20)),
        0,
        &mut rng,
    );
    for t in (50..4000).step_by(50) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    assert!(!game.calls.is_empty());
    assert!(
        game.calls.iter().all(|c| c.activator == Some(ent(20))),
        "{:?}",
        game.calls
    );
}

#[test]
fn callback_commands_run_in_order() {
    // A callback queues two emits; both dispatch, in queue order,
    // before the sequence's next step.
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    for name in ["ping", "announce"] {
        registry
            .register(
                ActionSpec {
                    name,
                    params: &[],
                    blocking: false,
                    doc: "",
                },
                |game: &mut FakeGame, inv: &mut Invocation<'_>| {
                    game.calls.push(Call {
                        action: if inv.subject == Some(ent(2)) {
                            "ping"
                        } else {
                            "announce"
                        },
                        subject: inv.subject,
                        activator: inv.activator,
                        time_ms: inv.time_ms,
                    });
                    StepOutcome::Done
                },
            )
            .unwrap();
    }
    let use_event = registry.declare_event("use").unwrap();
    registry
        .register(
            ActionSpec {
                name: "queue_two",
                params: &[],
                blocking: false,
                doc: "",
            },
            move |_game: &mut FakeGame, inv: &mut Invocation<'_>| {
                inv.commands.emit(ScriptEvent {
                    target: EventTarget::Entity(ent(2)),
                    event: use_event,
                    activator: inv.activator,
                });
                inv.commands.emit(ScriptEvent {
                    target: EventTarget::Entity(ent(3)),
                    event: use_event,
                    activator: inv.activator,
                });
                StepOutcome::Done
            },
        )
        .unwrap();
    let (mut registry, mut scripting) = load_with_registry(
        registry,
        vec![
            seq(
                "outer",
                OnBusy::Parallel,
                vec![call("queue_two"), call("announce")],
            ),
            seq("ping_seq", OnBusy::Parallel, vec![call("ping")]),
            seq("announce_seq", OnBusy::Parallel, vec![call("announce")]),
        ],
        vec![
            binding(1, &[], None, &[("use", "outer")]),
            binding(2, &[], None, &[("use", "ping_seq")]),
            binding(3, &[], None, &[("use", "announce_seq")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        Some(ent(9)),
        0,
        &mut rng,
    );
    let subjects: Vec<_> = game
        .calls
        .iter()
        .map(|c| c.subject.map(|e| e.get()))
        .collect();
    assert_eq!(subjects, vec![Some(2), Some(3), Some(1)]);
}

#[test]
fn handlerless_fan_out_charges_the_step_budget() {
    // Regression: a fan-out over members with no handler for the
    // event once cost no budget at all (and rescanned the member
    // list per member), so 1,000 fan-outs over 1,000 handlerless
    // members ran a million visits inside a 1,024-step budget.
    // Visits that start nothing now charge the step budget and the
    // fan-out remainder is dropped as step_capped.
    let steps: Vec<_> = (0..200)
        .map(|_| emit_to(AuthoredTarget::Targets, "use"))
        .collect();
    let mut bindings = vec![binding(1, &[], Some("all"), &[("use", "relay")])];
    for i in 0..500 {
        bindings.push(binding(10 + i, &["all"], None, &[]));
    }
    let (mut registry, mut scripting) =
        load_custom(vec![seq("relay", OnBusy::Parallel, steps)], bindings);
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let start = std::time::Instant::now();
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(report.started, 1);
    assert!(report.step_capped >= 1, "{report:?}");
    assert!(report.steps <= 1024, "{report:?}");

    // Scanning past handlers for other events charges too.
    let limits = RuntimeLimits {
        max_steps_per_emit: 10,
        ..RuntimeLimits::DEFAULT
    };
    let handlers: Vec<(&'static str, &'static str)> =
        (0..100).map(|_| ("trigger", "door")).collect();
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq("door", OnBusy::Parallel, vec![call("ping")])],
        vec![binding(1, &[], None, &handlers)],
        limits,
        vec![],
    );
    let mut game = FakeGame::default();
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(report.started, 0);
    assert_eq!(report.step_capped, 1);
}
