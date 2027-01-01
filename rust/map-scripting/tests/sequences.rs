//! Cooperative sequences and cursors (slice 8b).

mod common;

use common::*;
use map_scripting::{
    ActionRegistry, ActionSpec, AuthoredOp, AuthoredTarget, EventTarget, Invocation, OnBusy,
    RuntimeLimits, SchemaVersion, StepOutcome,
};
use std::borrow::Cow;

#[test]
fn pending_call_is_recalled_next_tick() {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame {
        door_travel_ticks: 2,
        ..FakeGame::default()
    };
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(4)),
        "use",
        None,
        0,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 1);
    scripting.tick(&mut registry, &mut game, 50, &mut rng);
    assert_eq!(game.calls.len(), 2, "pending not recalled");
    scripting.tick(&mut registry, &mut game, 100, &mut rng);
    // Third call answers Done; the sequence continues in the same
    // tick: emit opened to subject, announce runs.
    let actions: Vec<_> = game.calls.iter().map(|c| c.action).collect();
    assert_eq!(
        actions,
        vec!["door_move", "door_move", "door_move", "announce"]
    );
    assert_eq!(game.calls[3].time_ms, 100);
}

#[test]
fn abort_outcome_ends_cursor() {
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    registry.declare_event("use").unwrap();
    for (name, outcome) in [("ping", StepOutcome::Done), ("bail", StepOutcome::Abort)] {
        registry
            .register(
                ActionSpec {
                    name,
                    params: &[],
                    blocking: false,
                    doc: "",
                },
                move |game: &mut FakeGame, inv: &mut Invocation<'_>| {
                    game.calls.push(Call {
                        action: name,
                        subject: inv.subject,
                        activator: inv.activator,
                        time_ms: inv.time_ms,
                    });
                    outcome
                },
            )
            .unwrap();
    }
    let (mut registry, mut scripting) = load_with_registry(
        registry,
        vec![seq("s", OnBusy::Parallel, vec![call("bail"), call("ping")])],
        vec![binding(1, &[], None, &[("use", "s")])],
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
    assert_eq!(game.calls.len(), 1);
    assert_eq!(scripting.active(), 0);
}

#[test]
fn halt_ends_sequence() {
    let (mut registry, mut scripting) = load_custom(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![step(AuthoredOp::Halt), call("ping")],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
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
    assert_eq!(report.started, 1);
    assert!(game.calls.is_empty());
    assert_eq!(scripting.active(), 0);
}

#[test]
fn tick_budget_defers_rest_in_order() {
    let limits = RuntimeLimits {
        max_steps_per_tick: 5,
        ..RuntimeLimits::DEFAULT
    };
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![
                wait_ms(0),
                call("ping"),
                call("ping"),
                call("ping"),
                call("ping"),
            ],
        )],
        vec![
            binding(1, &[], None, &[("use", "s")]),
            binding(2, &[], None, &[("use", "s")]),
            binding(3, &[], None, &[("use", "s")]),
        ],
        limits,
        vec![],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    for entity in [1, 2, 3] {
        emit(
            &mut scripting,
            &mut registry,
            &mut game,
            EventTarget::Entity(ent(entity)),
            "use",
            None,
            0,
            &mut rng,
        );
    }
    let report = scripting.tick(&mut registry, &mut game, 50, &mut rng);
    assert!(report.budget_exhausted);
    assert_eq!(report.steps, 5);
    // First cursor runs its four calls, second runs one, third waits.
    let subjects: Vec<_> = game
        .calls
        .iter()
        .map(|c| c.subject.unwrap().get())
        .collect();
    assert_eq!(subjects, vec![1, 1, 1, 1, 2]);
    // Next tick the interrupted cursor continues before the third.
    scripting.tick(&mut registry, &mut game, 100, &mut rng);
    let subjects: Vec<_> = game
        .calls
        .iter()
        .map(|c| c.subject.unwrap().get())
        .collect();
    assert_eq!(subjects, vec![1, 1, 1, 1, 2, 2, 2, 2, 3, 3]);
    scripting.tick(&mut registry, &mut game, 150, &mut rng);
    assert_eq!(game.calls.len(), 12);
    assert_eq!(scripting.active(), 0);
}

#[test]
fn emit_step_budget_defers_to_tick() {
    let limits = RuntimeLimits {
        max_steps_per_emit: 3,
        ..RuntimeLimits::DEFAULT
    };
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![
                call("ping"),
                call("ping"),
                call("ping"),
                call("ping"),
                call("ping"),
            ],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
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
    assert_eq!(report.steps, 3);
    assert_eq!(report.step_capped, 1);
    assert_eq!(game.calls.len(), 3);
    scripting.tick(&mut registry, &mut game, 50, &mut rng);
    assert_eq!(game.calls.len(), 5);
    assert_eq!(scripting.active(), 0);
}

#[test]
fn on_busy_parallel_starts_each_time() {
    let (mut registry, mut scripting) = load_custom(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![wait_ms(1000), call("ping")],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    for _ in 0..3 {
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
    }
    assert_eq!(scripting.active(), 3);
    scripting.tick(&mut registry, &mut game, 1000, &mut rng);
    assert_eq!(game.calls.len(), 3);
}

#[test]
fn on_busy_ignore_drops_retrigger() {
    let (mut registry, mut scripting) = load_custom(
        vec![seq("s", OnBusy::Ignore, vec![wait_ms(1000), call("ping")])],
        vec![binding(1, &[], None, &[("use", "s")])],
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
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        100,
        &mut rng,
    );
    assert_eq!(report.busy_ignored, 1);
    assert_eq!(scripting.active(), 1);
    scripting.tick(&mut registry, &mut game, 1000, &mut rng);
    assert_eq!(game.calls.len(), 1);
    // After finishing, the next trigger starts again.
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        1000,
        &mut rng,
    );
    assert_eq!(scripting.active(), 1);
}

#[test]
fn on_busy_restart_cancels_and_rearms() {
    let (mut registry, mut scripting) = load_custom(
        vec![seq("s", OnBusy::Restart, vec![wait_ms(1000), call("ping")])],
        vec![binding(1, &[], None, &[("use", "s")])],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        Some(ent(8)),
        0,
        &mut rng,
    );
    let report = emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        Some(ent(9)),
        500,
        &mut rng,
    );
    assert_eq!(report.restarted, 1);
    assert_eq!(scripting.active(), 1);
    scripting.tick(&mut registry, &mut game, 1000, &mut rng);
    assert!(game.calls.is_empty(), "old wait survived restart");
    scripting.tick(&mut registry, &mut game, 1500, &mut rng);
    assert_eq!(game.calls.len(), 1);
    assert_eq!(game.calls[0].activator, Some(ent(9)));
}

#[test]
fn max_active_caps_cursors() {
    let limits = RuntimeLimits {
        max_active: 2,
        ..RuntimeLimits::DEFAULT
    };
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![wait_ms(1000), call("ping")],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
        limits,
        vec![],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let mut full = 0;
    for _ in 0..5 {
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
        full += report.active_full;
    }
    assert_eq!(scripting.active(), 2);
    assert_eq!(full, 3);
}

#[test]
fn detach_cancels_subject_cursors() {
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "waiter",
                OnBusy::Parallel,
                vec![wait_ms(1000), call("ping")],
            ),
            seq(
                "watcher",
                OnBusy::Parallel,
                vec![wait_ms(500), call("light_toggle")],
            ),
        ],
        vec![
            binding(1, &["gate"], None, &[("use", "waiter")]),
            binding(2, &[], None, &[("use", "watcher")]),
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
    // Watcher runs with entity 1 as activator.
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(2)),
        "use",
        Some(ent(1)),
        0,
        &mut rng,
    );
    assert_eq!(scripting.active(), 2);
    scripting.detach_entity(ent(1));
    assert_eq!(scripting.active(), 1);
    let gate = scripting.group(b"gate").unwrap();
    assert!(scripting.members(gate).is_empty());
    for t in [500, 1000, 1500] {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    assert_eq!(game.calls.len(), 1);
    assert_eq!(game.calls[0].action, "light_toggle");
    assert_eq!(game.calls[0].activator, None, "activator not cleared");
}

#[test]
fn detach_own_subject_from_callback() {
    let mut registry = ActionRegistry::<FakeGame>::new(SchemaVersion::new(1, 0));
    registry.declare_event("use").unwrap();
    registry
        .register(
            ActionSpec {
                name: "suicide",
                params: &[],
                blocking: false,
                doc: "",
            },
            |_game: &mut FakeGame, inv: &mut Invocation<'_>| {
                if let Some(subject) = inv.subject {
                    inv.commands.detach(subject);
                }
                StepOutcome::Done
            },
        )
        .unwrap();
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
    let (mut registry, mut scripting) = load_with_registry(
        registry,
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![call("suicide"), call("ping")],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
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
    assert!(game.calls.is_empty(), "step after self-detach ran");
    assert_eq!(scripting.active(), 0);
}

#[test]
fn late_bind_joins_groups_and_handlers() {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    // Unknown sequence names drop with a count, not a panic.
    let report =
        scripting.bind_entity(&binding(6, &["gate"], None, &[("use", "no_such_sequence")]));
    assert_eq!(report.dropped_handlers, 1);
    // A mover spawned mid-map joins the gate group in entity order;
    // unknown group and event names are ignored/dropped.
    let report = scripting.bind_entity(&binding(
        6,
        &["gate", "no_such_group"],
        Some("lights"),
        &[("opened", "gate_opened"), ("no_such_event", "gate_opened")],
    ));
    assert_eq!(report.dropped_handlers, 1);
    let gate = scripting.group(b"gate").unwrap();
    assert_eq!(scripting.members(gate), &[ent(4), ent(5), ent(6)][..]);
    let _ = (&mut registry, &mut game, &mut rng);
}

#[test]
fn sequences_only_move_forward() {
    // Property: generated sequences of calls/waits/emits to self run
    // at most their step count of steps per cursor pass and always
    // terminate; no step executes twice for one cursor.
    let mut seed = 0x1234_5678u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _case in 0..200 {
        let len = 1 + (next() % 12) as usize;
        let mut steps = Vec::new();
        for _ in 0..len {
            steps.push(match next() % 3 {
                0 => call("ping"),
                1 => wait_ms(10),
                _ => emit_to(AuthoredTarget::Group(Cow::Borrowed("nowhere")), "use"),
            });
        }
        let (mut registry, mut scripting) = load_custom(
            vec![seq("s", OnBusy::Parallel, steps)],
            vec![binding(1, &[], None, &[("use", "s")])],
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
        assert!(
            report.steps as usize <= len,
            "steps {} > len {len}",
            report.steps
        );
        let mut total_steps = report.steps;
        for t in (10..1000).step_by(10) {
            if scripting.active() == 0 {
                break;
            }
            total_steps += scripting.tick(&mut registry, &mut game, t, &mut rng).steps;
        }
        assert_eq!(scripting.active(), 0, "sequence did not terminate");
        assert!(
            total_steps as usize <= len,
            "total steps {total_steps} > len {len}"
        );
    }
}
