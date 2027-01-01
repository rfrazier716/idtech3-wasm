//! Determinism (both slices).

mod common;

use common::*;
use map_scripting::{EventTarget, LoadPolicy, MapScripting, RuntimeLimits};

fn run_session(tick_ms: i32) -> (Vec<Call>, Vec<map_scripting::TickReport>) {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame {
        door_travel_ticks: 1,
        ..FakeGame::default()
    };
    let mut rng = StockRand { seed: 12345 };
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
    let mut reports = Vec::new();
    let mut t = 1000 + tick_ms;
    while t <= 6000 {
        reports.push(scripting.tick(&mut registry, &mut game, t, &mut rng));
        t += tick_ms;
    }
    (game.calls, reports)
}

#[test]
fn same_seed_same_run_across_tick_rates() {
    // Waits whose due times fall on both grids fire at the same
    // times under 50 ms and 25 ms ticks.
    use map_scripting::OnBusy;
    let run = |tick_ms: i32| {
        let (mut registry, mut scripting) = load_custom(
            vec![seq(
                "s",
                OnBusy::Parallel,
                vec![
                    wait_ms(500),
                    call("ping"),
                    wait_ms(1000),
                    call("light_toggle"),
                ],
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
            1000,
            &mut rng,
        );
        let mut t = 1000 + tick_ms;
        while t <= 4000 {
            scripting.tick(&mut registry, &mut game, t, &mut rng);
            t += tick_ms;
        }
        game.calls
    };
    assert_eq!(run(50), run(25));
    assert_eq!(run(50)[0].time_ms, 1500);
    assert_eq!(run(50)[1].time_ms, 2500);
}

#[test]
fn same_inputs_same_call_log() {
    let (calls_a, reports_a) = run_session(50);
    let (calls_b, reports_b) = run_session(50);
    assert_eq!(calls_a, calls_b);
    assert_eq!(reports_a, reports_b);
    assert!(!calls_a.is_empty());
}

#[test]
fn runtime_digest_is_pinned() {
    // FNV-1a over the pinned session's call log (counts and entity
    // numbers as u64, times as i64); the wasm scratch crate runs the
    // same digest_session() under Node and must agree bit for bit.
    // Re-pinned when the fixture's StockRand began returning the
    // full 32-bit state the ScriptRng contract requires: WaitRange
    // draws (and pick_one choices) now read varying high bits
    // instead of pinning at the range minimum.
    assert_eq!(digest_session(), 0x5237_136f_0643_4794);
}

#[test]
fn load_is_order_stable() {
    let registry = game_registry();
    let script = stock_script(COMPANION);
    let (first, first_report) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .unwrap();
    let (second, second_report) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(first_report, second_report);
    for name in [
        &b"gate"[..],
        b"GATE",
        b"lights",
        b"relay1",
        b"loop_a",
        b"narcissus",
    ] {
        assert_eq!(first.group(name), second.group(name), "{name:?}");
        let group = first.group(name).unwrap();
        assert_eq!(first.members(group), second.members(group));
    }
    for name in [&b"gate_opened"[..], b"intro", b"stock_1", b"stock_14"] {
        assert_eq!(first.sequence(name), second.sequence(name), "{name:?}");
        assert!(first.sequence(name).is_some());
    }
    for name in [&b"stage"[..], b"flags"] {
        assert_eq!(first.register(name), second.register(name), "{name:?}");
        assert!(first.register(name).is_some());
    }
}
