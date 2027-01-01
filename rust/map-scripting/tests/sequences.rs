//! Cooperative yielding sequences (slice 8b).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8b: door_move answering Pending three times is called on four consecutive ticks, then the sequence continues in the Done tick"]
fn pending_recalls_same_action_next_tick() {}

#[test]
#[ignore = "fill 8b: an action answering Abort ends the cursor; later steps never run"]
fn abort_ends_sequence() {}

#[test]
#[ignore = "fill 8b: halt ends the cursor as finished, not aborted"]
fn halt_ends_sequence() {}

#[test]
#[ignore = "fill 8b: max_steps_per_tick 5 with three ready cursors of 4 steps: tick 1 runs 5 steps, budget_exhausted; tick 2 continues the interrupted cursor first"]
fn tick_budget_resumes_in_order() {}

#[test]
#[ignore = "fill 8b: a started sequence past max_steps_per_emit is left ready (step_capped) and resumes on the next tick"]
fn emit_step_budget_defers_rest() {}

#[test]
#[ignore = "fill 8b: second event while running: Parallel starts a second cursor, Ignore counts busy_ignored, Restart cancels the first (restarted) and starts with the new activator"]
fn on_busy_parallel_ignore_restart() {}

#[test]
#[ignore = "fill 8b: at max_active live cursors a start is dropped and counted active_full"]
fn max_active_drops_new_starts() {}

#[test]
#[ignore = "fill 8b: detach cancels cursors whose subject is the entity and their waits; cursors with it as activator continue with None; groups no longer list it"]
fn detach_cancels_subject_and_clears_activator() {}

#[test]
#[ignore = "fill 8b: a callback queueing detach of its own subject ends its cursor after the call returns; no later step of it runs"]
fn detach_from_callback_is_safe() {}

#[test]
#[ignore = "fill 8b: an entity bound after load with targetname gate receives the next Targets fan-out in entity order; unknown names ignored"]
fn bind_entity_late_joins_existing_groups() {}

#[test]
#[ignore = "fill 8b: every compiled sequence runs at most len steps per pass (forward-only branches); property over seeded sequences"]
fn no_loops_within_a_sequence() {}
