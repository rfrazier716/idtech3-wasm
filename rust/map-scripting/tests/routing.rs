//! Trigger, relay and named-event routing (slice 8b).
//!
//! Oracle: `oracle::use_targets` and `oracle::pick_target`
//! (`G_Find`, `G_UseTargets`, `G_PickTarget` in
//! `engine/code/game/g_utils.c`; `target_relay_use` in `g_target.c`).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8b: Targets fan-out over STOCK_LUMP visits the same entities in the same order as oracle::use_targets (ascending entity number, Q_stricmp: gate and GATE both)"]
fn use_targets_matches_stock_order_and_case() {}

#[test]
#[ignore = "fill 8b: narcissus targeting itself: no handler runs, self_skipped counts 1 (stock Entity used itself)"]
fn use_targets_skips_self() {}

#[test]
#[ignore = "fill 8b: a callback queues detach of the subject mid-fanout: remaining targets are skipped, source_detached 1, matches oracle remove_source_after"]
fn fanout_stops_when_source_detached() {}

#[test]
#[ignore = "fill 8b: with StockRand, the chosen light equals oracle::pick_target for 1,000 seeds; only the first 32 members are candidates; subject not excluded"]
fn pick_one_matches_g_picktarget() {}

#[test]
#[ignore = "fill 8b: EventTarget::Group reaches every member, Global runs map-global handlers in document order, Entity one entity"]
fn group_and_global_targets() {}

#[test]
#[ignore = "fill 8b: an entity with lump on_trigger then companion trigger binding runs both, lump first"]
fn handlers_run_in_binding_order() {}

#[test]
#[ignore = "fill 8b: an event with no handler on the receiver starts nothing (stock null use)"]
fn unhandled_events_do_nothing() {}

#[test]
#[ignore = "fill 8b: emit runs the started sequence's steps up to its first wait inside emit_event; the caller's next step runs after"]
fn dispatch_is_synchronous_until_first_yield() {}

#[test]
#[ignore = "fill 8b: loop_a <-> loop_b with no wait: exactly max_recursion_depth levels run, depth_capped counts the dropped emit, no panic or stack overflow at depth 255"]
fn mutual_relay_cycle_caps_at_depth() {}

#[test]
#[ignore = "fill 8b: a group of 64 each emitting to the group again: started never exceeds max_dispatch_per_emit, dispatch_capped counts the rest"]
fn wide_fanout_capped_per_emit() {}

#[test]
#[ignore = "fill 8b: trigger -> relay -> delay -> door: every call sees the original activator, through the delay's wait"]
fn activator_carried_through_chain() {}

#[test]
#[ignore = "fill 8b: two queued emits from one callback dispatch in queue order before the sequence's next step"]
fn callback_emits_run_after_return_in_order() {}
