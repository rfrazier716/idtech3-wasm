//! Determinism (both slices).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

use common::{COMPANION, game_registry, stock_script};
use map_scripting::{LoadPolicy, MapScripting, RuntimeLimits};

#[test]
#[ignore = "fill 8b: the consumer map under ticks of 50 ms and 25 ms gives the same call log times for waits whose due times fall on both grids"]
fn same_seed_same_run_across_tick_rates() {}

#[test]
#[ignore = "fill 8b: two runs with the same seed, inputs and times give identical call logs and reports"]
fn same_inputs_same_call_log() {}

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
