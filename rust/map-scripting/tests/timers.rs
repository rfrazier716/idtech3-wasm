//! Deterministic waits and the caller's randomness (slice 8b).
//!
//! Oracle: `oracle::next_think` and `oracle::think_fires`
//! (`Use_Target_Delay`, `multi_trigger`, `func_timer_think`,
//! `G_RunThink`; `random()`/`crandom()` in `q_shared.h`, f32).

mod common;

use common::*;
use map_scripting::{
    AuthoredOp, AuthoredTarget, EventTarget, OnBusy, ScriptRng, TimerQueue, draw_range,
    stock_clamp_random, stock_next_think,
};
use std::borrow::Cow;

#[test]
fn stock_next_think_matches_qvm_f32() {
    for level_time in [0, 1, (1 << 24) - 1, (1 << 24) + 1, i32::MAX - 5000] {
        for (wait, random) in [
            (1.5, 0.25),
            (2.0, 0.5),
            (0.5, 0.0),
            (1.0, -99.0),
            (-1.0, 0.25),
        ] {
            for rand15 in 0..32768 {
                let crandom = 2.0f32 * (rand15 as f32 / 32767.0f32 - 0.5f32);
                assert_eq!(
                    stock_next_think(level_time, wait, random, crandom),
                    oracle::next_think(level_time, wait, random, rand15),
                    "level {level_time} wait {wait} random {random} rand {rand15}"
                );
            }
        }
    }
}

#[test]
fn crandom_stock_matches_q_shared() {
    let mut rng = StockRand { seed: 999 };
    let mut seed = 999i32;
    for _ in 0..100_000 {
        seed = seed.wrapping_mul(69069).wrapping_add(1);
        let expected = 2.0f32 * (((seed & 0x7fff) as f32) / 32767.0f32 - 0.5f32);
        assert_eq!(rng.crandom_stock().to_bits(), expected.to_bits());
    }
}

#[test]
fn stock_clamp_random_keeps_frametime_quirk() {
    assert_eq!(stock_clamp_random(1.0, 1.0), -99.0);
    assert_eq!(stock_clamp_random(2.0, 0.5), 0.5);
    assert_eq!(stock_clamp_random(0.5, 0.5), -99.5);
}

#[test]
fn draw_range_inclusive_and_reproducible() {
    let mut rng = SeqRng {
        draws: vec![0, u32::MAX],
        next: 0,
    };
    assert_eq!(draw_range(&mut rng, -5, 7), -5);
    assert_eq!(draw_range(&mut rng, -5, 7), 7);
    let mut rng = SeqRng {
        draws: vec![0, u32::MAX, 0x8000_0000],
        next: 0,
    };
    assert_eq!(draw_range(&mut rng, i32::MIN, i32::MAX), i32::MIN);
    assert_eq!(draw_range(&mut rng, i32::MIN, i32::MAX), i32::MAX);
    assert_eq!(draw_range(&mut rng, i32::MIN, i32::MAX), 0);
    let mut a = StockRand { seed: 42 };
    let mut b = StockRand { seed: 42 };
    for _ in 0..1000 {
        assert_eq!(draw_range(&mut a, 100, 300), draw_range(&mut b, 100, 300));
    }
}

fn waiter() -> (
    map_scripting::ActionRegistry<FakeGame>,
    map_scripting::MapScripting,
) {
    load_custom(
        vec![seq(
            "waiter",
            OnBusy::Parallel,
            vec![wait_ms(250), call("ping")],
        )],
        vec![binding(1, &[], None, &[("use", "waiter")])],
    )
}

#[test]
fn waits_fire_on_first_tick_at_or_after_due() {
    for grid in [50, 33, 100] {
        let (mut registry, mut scripting) = waiter();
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
        let mut t = 0;
        while game.calls.is_empty() {
            t += grid;
            scripting.tick(&mut registry, &mut game, t, &mut rng);
            assert!(t < 1000);
        }
        assert!(oracle::think_fires(250, t) && !oracle::think_fires(250, t - grid));
        assert_eq!(game.calls[0].time_ms, t);
    }
}

#[test]
fn wait_zero_yields_one_tick() {
    // A wait taken during a tick never resumes in that same tick.
    let (mut registry, mut scripting) = load_custom(
        vec![seq(
            "s",
            OnBusy::Parallel,
            vec![wait_ms(50), wait_ms(0), call("ping")],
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
    scripting.tick(&mut registry, &mut game, 50, &mut rng);
    assert!(game.calls.is_empty(), "wait 0 must yield: {:?}", game.calls);
    scripting.tick(&mut registry, &mut game, 50, &mut rng);
    assert_eq!(game.calls.len(), 1);
}

#[test]
fn equal_due_times_fire_in_schedule_order() {
    let (mut registry, mut scripting) = load_custom(
        vec![seq("s", OnBusy::Parallel, vec![wait_ms(100), call("ping")])],
        vec![
            binding(1, &[], None, &[("use", "s")]),
            binding(2, &[], None, &[("use", "s")]),
            binding(3, &[], None, &[("use", "s")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    for entity in [3, 1, 2] {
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
    scripting.tick(&mut registry, &mut game, 100, &mut rng);
    let subjects: Vec<_> = game.calls.iter().map(|c| c.subject).collect();
    assert_eq!(subjects, vec![Some(ent(3)), Some(ent(1)), Some(ent(2))]);
}

#[test]
fn timer_queue_full_hands_item_back() {
    let mut queue = TimerQueue::with_capacity(2);
    assert!(queue.schedule(10, "a").is_ok());
    assert!(queue.schedule(5, "b").is_ok());
    assert_eq!(queue.schedule(1, "c"), Err("c"));
    assert_eq!(queue.len(), 2);
    assert_eq!(queue.pop_due(4), None);
    assert_eq!(queue.pop_due(5), Some((5, "b")));
    assert_eq!(queue.pop_due(100), Some((10, "a")));
    assert!(queue.is_empty());
}

#[test]
fn draw_order_is_step_order() {
    // One pick_one draw before a WaitRange shifts the wait by exactly
    // one draw in the stream.
    let build = || {
        load_custom(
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
                seq(
                    "waiter",
                    OnBusy::Parallel,
                    vec![
                        step(AuthoredOp::WaitRange {
                            min_ms: 0,
                            max_ms: 100_000,
                        }),
                        call("ping"),
                    ],
                ),
                seq("light", OnBusy::Parallel, vec![call("light_toggle")]),
            ],
            vec![
                binding(1, &[], None, &[("trigger", "pick"), ("use", "waiter")]),
                binding(2, &["lights"], None, &[("use", "light")]),
                binding(3, &["lights"], None, &[("use", "light")]),
            ],
        )
    };
    // Full-range draws: draw_range is multiply-shift over u32, so the
    // scripted stream carries full-width values.
    let draws = vec![1u32, 0x4000_0000, 0x8000_0000];
    let mut probe = SeqRng {
        draws: draws.clone(),
        next: 0,
    };
    let _ = probe.next_u32();
    let first = draw_range(&mut probe, 0, 100_000);
    let second = draw_range(&mut probe, 0, 100_000);
    assert_ne!(first, second);
    for (with_pick, due) in [(true, first), (false, 0)] {
        let (mut registry, mut scripting) = build();
        let mut game = FakeGame::default();
        let mut rng = SeqRng {
            draws: draws.clone(),
            next: 0,
        };
        if with_pick {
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
        }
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
        if due > 0 {
            scripting.tick(&mut registry, &mut game, due - 1, &mut rng);
            assert!(
                game.calls.iter().all(|c| c.action != "ping"),
                "ping before due {due}"
            );
        }
        scripting.tick(&mut registry, &mut game, due, &mut rng);
        assert!(
            game.calls.iter().any(|c| c.action == "ping"),
            "no ping at due {due}"
        );
    }
}

fn stock_rand15(seed: i32) -> i32 {
    seed.wrapping_mul(69069).wrapping_add(1) & 0x7fff
}

#[test]
fn stock_delay_sequence_matches_target_delay() {
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "delay",
                OnBusy::Restart,
                vec![
                    step(AuthoredOp::WaitStock {
                        wait_s: 1.5,
                        random_s: 0.25,
                    }),
                    emit_to(AuthoredTarget::Targets, "use"),
                ],
            ),
            seq("door", OnBusy::Parallel, vec![call("ping")]),
        ],
        vec![
            binding(1, &[], Some("gate"), &[("use", "delay")]),
            binding(2, &["gate"], None, &[("use", "door")]),
        ],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 31337 };
    let due = oracle::next_think(1000, 1.5, 0.25, stock_rand15(31337));
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        Some(ent(9)),
        1000,
        &mut rng,
    );
    let mut t = 1000;
    while game.calls.is_empty() {
        t += 50;
        scripting.tick(&mut registry, &mut game, t, &mut rng);
        assert!(t < due + 1000);
    }
    assert!(t >= due && t - 50 < due, "fired {t}, due {due}");
    assert_eq!(game.calls[0].subject, Some(ent(2)));
    assert_eq!(game.calls[0].activator, Some(ent(9)));
}

#[test]
fn stock_func_timer_sequence_matches() {
    // func_timer_think: use targets, nextthink = level.time + 1000 *
    // (wait + crandom() * random). The register guard is the toggle:
    // func_timer_use flips it off, the next self-emit aborts.
    let registers = vec![map_scripting::RegisterDecl {
        name: Cow::Borrowed("on"),
        scope: map_scripting::Scope::Global,
        kind: map_scripting::RegisterKind::Int { min: 0, max: 1 },
        initial: 1,
        origin: map_scripting::Origin::Game,
    }];
    let (mut registry, mut scripting) = load_custom_limits(
        vec![
            seq(
                "timer",
                OnBusy::Ignore,
                vec![
                    step(AuthoredOp::Guard {
                        scope: map_scripting::Scope::Global,
                        reg: Cow::Borrowed("on"),
                        pred: map_scripting::Pred::Eq(1),
                        on_fail: map_scripting::OnFail::Abort,
                    }),
                    emit_to(AuthoredTarget::Targets, "use"),
                    step(AuthoredOp::WaitStock {
                        wait_s: 2.0,
                        random_s: 0.5,
                    }),
                    emit_to(AuthoredTarget::Subject, "use"),
                ],
            ),
            seq("light", OnBusy::Parallel, vec![call("light_toggle")]),
            seq(
                "off",
                OnBusy::Parallel,
                vec![step(AuthoredOp::Reg {
                    scope: map_scripting::Scope::Global,
                    reg: Cow::Borrowed("on"),
                    op: map_scripting::RegOp::Set(0),
                })],
            ),
        ],
        vec![
            binding(
                1,
                &[],
                Some("lights"),
                &[("use", "timer"), ("trigger", "off")],
            ),
            binding(2, &["lights"], None, &[("use", "light")]),
        ],
        map_scripting::RuntimeLimits::DEFAULT,
        registers,
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 4242 };
    let mut seed = 4242i32;
    let mut expected = vec![0];
    let mut due: i32 = 0;
    for _ in 0..19 {
        seed = seed.wrapping_mul(69069).wrapping_add(1);
        // The think runs on the first 10 ms tick at or after due, and
        // the next due is computed from that tick's level.time.
        let fire = (due + 9) / 10 * 10;
        due = oracle::next_think(fire, 2.0, 0.5, seed & 0x7fff);
        expected.push(due);
    }
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        Some(ent(1)),
        0,
        &mut rng,
    );
    for t in (0..=*expected.last().unwrap() + 100).step_by(10) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    let fired: Vec<i32> = game.calls.iter().map(|c| c.time_ms).collect();
    // Fires on the first 10 ms tick at or after each oracle due time;
    // the next due is computed from that tick, as stock think does.
    assert_eq!(fired.len(), 20, "{fired:?}");
    for (fire, due) in fired.iter().zip(&expected) {
        assert!(fire >= due && fire - 10 < *due, "fire {fire} due {due}");
    }
    // Toggle off: the pending self-emit aborts on the guard.
    let before = game.calls.len();
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "trigger",
        None,
        *expected.last().unwrap(),
        &mut rng,
    );
    for t in (*expected.last().unwrap()..*expected.last().unwrap() + 10_000).step_by(50) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    assert_eq!(
        game.calls.len(),
        before,
        "timer kept firing after toggle off"
    );
}

#[test]
fn stock_trigger_multiple_wait_matches() {
    // multi_trigger: fire, then nextthink = level.time + (wait +
    // random * crandom()) * 1000; retrigger during the wait is
    // ignored (nextthink set). wait -1 is one-shot via a guard.
    let registers = vec![map_scripting::RegisterDecl {
        name: Cow::Borrowed("fired"),
        scope: map_scripting::Scope::Global,
        kind: map_scripting::RegisterKind::Int { min: 0, max: 1 },
        initial: 0,
        origin: map_scripting::Origin::Game,
    }];
    let (mut registry, mut scripting) = load_custom_limits(
        vec![
            seq(
                "multi",
                OnBusy::Ignore,
                vec![
                    emit_to(AuthoredTarget::Targets, "use"),
                    step(AuthoredOp::WaitStock {
                        wait_s: 2.0,
                        random_s: 0.5,
                    }),
                ],
            ),
            seq(
                "once",
                OnBusy::Ignore,
                vec![
                    step(AuthoredOp::Guard {
                        scope: map_scripting::Scope::Global,
                        reg: Cow::Borrowed("fired"),
                        pred: map_scripting::Pred::Eq(0),
                        on_fail: map_scripting::OnFail::Abort,
                    }),
                    step(AuthoredOp::Reg {
                        scope: map_scripting::Scope::Global,
                        reg: Cow::Borrowed("fired"),
                        op: map_scripting::RegOp::Set(1),
                    }),
                    emit_to(AuthoredTarget::Targets, "use"),
                ],
            ),
            seq("door", OnBusy::Parallel, vec![call("ping")]),
        ],
        vec![
            binding(
                1,
                &[],
                Some("gate"),
                &[("trigger", "multi"), ("use", "once")],
            ),
            binding(2, &["gate"], None, &[("use", "door")]),
        ],
        map_scripting::RuntimeLimits::DEFAULT,
        registers,
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 5150 };
    let due = oracle::next_think(0, 2.0, 0.5, stock_rand15(5150));
    for t in [0, 100, 200] {
        let report = emit(
            &mut scripting,
            &mut registry,
            &mut game,
            EventTarget::Entity(ent(1)),
            "trigger",
            Some(ent(9)),
            t,
            &mut rng,
        );
        if t > 0 {
            assert_eq!(report.busy_ignored, 1, "retrigger at {t} not ignored");
        }
    }
    assert_eq!(game.calls.len(), 1);
    // Rearm: after the wait the trigger fires again.
    scripting.tick(&mut registry, &mut game, due, &mut rng);
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "trigger",
        Some(ent(9)),
        due,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 2);
    // One-shot: second use does nothing.
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        due,
        &mut rng,
    );
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "use",
        None,
        due + 1000,
        &mut rng,
    );
    assert_eq!(game.calls.len(), 3);
}

#[test]
fn draw_range_contract_full_width_stream() {
    // The trait contract: next_u32 is uniform over the full u32
    // range. The stock generator returning its full state spreads
    // range draws across the range...
    let mut rng = StockRand { seed: 42 };
    let draws: Vec<i32> = (0..1000).map(|_| draw_range(&mut rng, 100, 300)).collect();
    assert!(draws.iter().all(|d| (100..=300).contains(d)));
    assert!(*draws.iter().min().unwrap() < 150);
    assert!(*draws.iter().max().unwrap() > 250);
    // ...while a low-bits-only stream (stock rand()'s 15-bit result
    // returned as-is, against the contract) pins at the minimum by
    // construction of the multiply-shift. Pinned here so the
    // contract boundary is a tested fact, not a surprise.
    struct LowBits(u32);
    impl ScriptRng for LowBits {
        fn next_u32(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(69069).wrapping_add(1);
            self.0 & 0x7fff
        }
    }
    let mut low = LowBits(42);
    for _ in 0..100 {
        assert_eq!(draw_range(&mut low, 100, 300), 100);
    }
}
