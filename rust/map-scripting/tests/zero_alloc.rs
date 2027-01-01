//! Steady-state allocation (slice 8b): once loaded, tick and emit
//! allocate nothing while cursors, waits and commands stay under
//! their limits (counting global allocator in this test binary, the
//! world-entities/vfx precedent). The game context here only counts,
//! so the fixture itself never allocates.

mod common;

use common::*;
use map_scripting::{
    ActionRegistry, ActionSpec, AuthoredTarget, EventTarget, Invocation, OnBusy, SchemaVersion,
    StepOutcome,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct CountingAlloc;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.set(ALLOCS.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[derive(Default)]
struct CountingGame {
    calls: usize,
}

#[test]
fn tick_and_emit_allocate_nothing_in_steady_state() {
    let mut registry = ActionRegistry::<CountingGame>::new(SchemaVersion::new(1, 0));
    registry.declare_event("use").unwrap();
    registry
        .register(
            ActionSpec {
                name: "ping",
                params: &[],
                blocking: false,
                doc: "",
            },
            |game: &mut CountingGame, _inv: &mut Invocation<'_>| {
                game.calls += 1;
                StepOutcome::Done
            },
        )
        .unwrap();
    let mut script = map_scripting::AuthoredScript::new();
    script.sequences = vec![seq(
        "loop",
        OnBusy::Parallel,
        vec![
            call("ping"),
            wait_ms(50),
            emit_to(AuthoredTarget::Subject, "use"),
        ],
    )];
    script.bindings = vec![binding(1, &[], None, &[("use", "loop")])];
    let (mut scripting, report) = map_scripting::MapScripting::load(
        &registry,
        &script,
        map_scripting::LoadPolicy::Strict,
        map_scripting::RuntimeLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(report.errors().count(), 0);
    let use_event = registry.event(b"use").unwrap();
    let mut game = CountingGame::default();
    let mut rng = StockRand { seed: 1 };
    let mut run = |scripting: &mut map_scripting::MapScripting,
                   registry: &mut ActionRegistry<CountingGame>,
                   game: &mut CountingGame,
                   from: i32,
                   ticks: i32| {
        for i in 0..ticks {
            let t = from + i * 50;
            if i % 100 == 0 {
                scripting.emit_event(
                    registry,
                    game,
                    map_scripting::ScriptEvent {
                        target: EventTarget::Entity(ent(1)),
                        event: use_event,
                        activator: None,
                    },
                    t,
                    &mut rng,
                );
            }
            scripting.tick(registry, game, t, &mut rng);
        }
    };
    // Warm up: reserves reach steady state.
    run(&mut scripting, &mut registry, &mut game, 0, 200);
    assert!(game.calls > 0);
    ALLOCS.set(0);
    run(&mut scripting, &mut registry, &mut game, 10_000, 1000);
    assert_eq!(ALLOCS.get(), 0, "steady-state tick/emit allocated");
}
