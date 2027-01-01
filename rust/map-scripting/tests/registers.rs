//! Bounded registers and guards (slice 8b).
//!
//! No stock oracle: ET's Accum/GlobalAccum are what this replaces
//! (clean-room; GPL-3.0 code is never consulted as a template).

mod common;

use common::*;
use map_scripting::program::{apply_reg_op, test_pred};
use map_scripting::{
    AuthoredOp, EventTarget, OnBusy, OnFail, Origin, Pred, RegOp, RegisterDecl, RegisterError,
    RegisterKind, RuntimeLimits, Scope,
};
use std::borrow::Cow;

fn decl(
    name: &'static str,
    scope: Scope,
    kind: RegisterKind,
    initial: i32,
) -> RegisterDecl<'static> {
    RegisterDecl {
        name: Cow::Borrowed(name),
        scope,
        kind,
        initial,
        origin: Origin::Game,
    }
}

fn reg_step(scope: Scope, reg: &'static str, op: RegOp) -> map_scripting::AuthoredStep<'static> {
    step(AuthoredOp::Reg {
        scope,
        reg: Cow::Borrowed(reg),
        op,
    })
}

#[test]
fn add_saturates_at_bounds() {
    let kind = RegisterKind::Int { min: -5, max: 5 };
    assert_eq!(apply_reg_op(kind, 5, RegOp::Add(1)), 5);
    assert_eq!(apply_reg_op(kind, -5, RegOp::Add(-1)), -5);
    assert_eq!(apply_reg_op(kind, 3, RegOp::Add(100)), 5);
    let wide = RegisterKind::Int {
        min: i32::MIN,
        max: i32::MAX,
    };
    assert_eq!(apply_reg_op(wide, i32::MAX, RegOp::Add(1)), i32::MAX);
    assert_eq!(apply_reg_op(wide, i32::MIN, RegOp::Add(-1)), i32::MIN);
    assert_eq!(apply_reg_op(kind, 0, RegOp::Set(99)), 5);
}

#[test]
fn bit_ops_touch_one_bit() {
    assert_eq!(apply_reg_op(RegisterKind::Bits, 0, RegOp::SetBit(0)), 1);
    assert_eq!(
        apply_reg_op(RegisterKind::Bits, 0, RegOp::SetBit(31)),
        i32::MIN
    );
    assert_eq!(apply_reg_op(RegisterKind::Bits, -1, RegOp::ClearBit(0)), -2);
    assert_eq!(
        apply_reg_op(RegisterKind::Bits, -1, RegOp::ClearBit(31)),
        i32::MAX
    );
    assert_eq!(
        apply_reg_op(RegisterKind::Bits, 0, RegOp::Set(0x1234_5678)),
        0x1234_5678
    );
}

#[test]
fn predicates_cover_every_kind() {
    assert!(test_pred(3, Pred::Eq(3)) && !test_pred(3, Pred::Eq(4)));
    assert!(test_pred(3, Pred::Ne(4)) && !test_pred(3, Pred::Ne(3)));
    assert!(test_pred(3, Pred::Lt(4)) && !test_pred(3, Pred::Lt(3)));
    assert!(test_pred(3, Pred::Le(3)) && !test_pred(3, Pred::Le(2)));
    assert!(test_pred(3, Pred::Gt(2)) && !test_pred(3, Pred::Gt(3)));
    assert!(test_pred(3, Pred::Ge(3)) && !test_pred(3, Pred::Ge(4)));
    assert!(test_pred(1, Pred::BitSet(0)) && !test_pred(1, Pred::BitSet(1)));
    assert!(test_pred(i32::MIN, Pred::BitSet(31)));
    assert!(test_pred(0, Pred::BitClear(31)) && !test_pred(i32::MIN, Pred::BitClear(31)));
    assert!(test_pred(i32::MIN, Pred::Eq(i32::MIN)));
    assert!(test_pred(i32::MAX, Pred::Ge(i32::MAX)));
}

#[test]
fn entity_rows_are_per_subject() {
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq(
            "mark",
            OnBusy::Parallel,
            vec![reg_step(Scope::Subject, "flags", RegOp::SetBit(2))],
        )],
        vec![
            binding(4, &["gate"], None, &[("use", "mark")]),
            binding(5, &["gate"], None, &[("use", "mark")]),
        ],
        RuntimeLimits::DEFAULT,
        vec![decl("flags", Scope::Subject, RegisterKind::Bits, 0)],
    );
    let mut game = FakeGame::default();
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
    let flags = scripting.register(b"flags").unwrap();
    assert_eq!(scripting.read_register(flags, Some(ent(4))), Some(4));
    assert_eq!(scripting.read_register(flags, Some(ent(5))), Some(0));
}

#[test]
fn guard_abort_and_skip_to() {
    let registers = vec![decl(
        "stage",
        Scope::Global,
        RegisterKind::Int { min: 0, max: 3 },
        0,
    )];
    let guard = |on_fail: OnFail<'static>| {
        step(AuthoredOp::Guard {
            scope: Scope::Global,
            reg: Cow::Borrowed("stage"),
            pred: Pred::Ge(1),
            on_fail,
        })
    };
    let (mut registry, mut scripting) = load_custom_limits(
        vec![
            seq(
                "aborter",
                OnBusy::Parallel,
                vec![guard(OnFail::Abort), call("ping")],
            ),
            seq(
                "skipper",
                OnBusy::Parallel,
                vec![
                    guard(OnFail::SkipTo(Cow::Borrowed("done"))),
                    call("ping"),
                    step(AuthoredOp::Label(Cow::Borrowed("done"))),
                    call("light_toggle"),
                ],
            ),
        ],
        vec![binding(
            1,
            &[],
            None,
            &[("use", "aborter"), ("trigger", "skipper")],
        )],
        RuntimeLimits::DEFAULT,
        registers,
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
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "trigger",
        None,
        0,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 1);
    assert_eq!(game.calls[0].action, "light_toggle");
    let stage = scripting.register(b"stage").unwrap();
    scripting.write_register(stage, None, 1).unwrap();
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
    assert_eq!(game.calls.last().unwrap().action, "ping");
}

#[test]
fn branch_if_jumps_forward_only() {
    let registers = vec![decl(
        "stage",
        Scope::Global,
        RegisterKind::Int { min: 0, max: 3 },
        0,
    )];
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![
                step(AuthoredOp::BranchIf {
                    scope: Scope::Global,
                    reg: Cow::Borrowed("stage"),
                    pred: Pred::Eq(3),
                    to: Cow::Borrowed("done"),
                }),
                call("ping"),
                step(AuthoredOp::Label(Cow::Borrowed("done"))),
                call("light_toggle"),
            ],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
        RuntimeLimits::DEFAULT,
        registers,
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
    assert_eq!(actions, vec!["ping", "light_toggle"]);
    let stage = scripting.register(b"stage").unwrap();
    scripting.write_register(stage, None, 3).unwrap();
    game.calls.clear();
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
    assert_eq!(actions, vec!["light_toggle"]);
}

#[test]
fn wait_while_rechecks_each_tick() {
    let registers = vec![decl(
        "stage",
        Scope::Global,
        RegisterKind::Int { min: 0, max: 3 },
        0,
    )];
    let (mut registry, mut scripting) = load_custom_limits(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![
                step(AuthoredOp::WaitWhile {
                    scope: Scope::Global,
                    reg: Cow::Borrowed("stage"),
                    pred: Pred::Lt(2),
                }),
                call("ping"),
            ],
        )],
        vec![binding(1, &[], None, &[("use", "s")])],
        RuntimeLimits::DEFAULT,
        registers,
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
    for t in [50, 100, 150] {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    assert!(game.calls.is_empty());
    let stage = scripting.register(b"stage").unwrap();
    scripting.write_register(stage, None, 2).unwrap();
    scripting.tick(&mut registry, &mut game, 200, &mut rng);
    assert_eq!(game.calls.len(), 1);
    assert_eq!(game.calls[0].time_ms, 200);
}

#[test]
fn game_write_register_checks_bounds() {
    let (_registry, mut scripting) = load_stock();
    let stage = scripting.register(b"stage").unwrap();
    let flags = scripting.register(b"flags").unwrap();
    assert_eq!(
        scripting.write_register(stage, None, 4),
        Err(RegisterError::OutOfRange)
    );
    assert_eq!(
        scripting.write_register(stage, None, -1),
        Err(RegisterError::OutOfRange)
    );
    assert!(scripting.write_register(stage, None, 3).is_ok());
    assert_eq!(scripting.read_register(stage, None), Some(3));
    let unknown = map_scripting::RegId {
        entity_scope: false,
        index: 99,
    };
    assert_eq!(
        scripting.write_register(unknown, None, 0),
        Err(RegisterError::UnknownRegister)
    );
    assert_eq!(scripting.read_register(unknown, None), None);
    assert_eq!(
        scripting.write_register(flags, Some(ent(99)), 1),
        Err(RegisterError::UnboundEntity)
    );
    assert_eq!(scripting.read_register(flags, Some(ent(99))), None);
    assert!(scripting.write_register(flags, Some(ent(4)), -1).is_ok());
    assert_eq!(scripting.read_register(flags, Some(ent(4))), Some(-1));
}

#[test]
fn reset_restores_initial_values() {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    let stage = scripting.register(b"stage").unwrap();
    let flags = scripting.register(b"flags").unwrap();
    scripting.write_register(stage, None, 3).unwrap();
    scripting.write_register(flags, Some(ent(4)), -1).unwrap();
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
    assert_eq!(scripting.active(), 1);
    scripting.reset(1000);
    assert_eq!(scripting.read_register(stage, None), Some(0));
    assert_eq!(scripting.read_register(flags, Some(ent(4))), Some(0));
    assert_eq!(scripting.active(), 0);
    for t in (1050..3000).step_by(50) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    assert!(
        game.calls.is_empty(),
        "wait survived reset: {:?}",
        game.calls
    );
}
