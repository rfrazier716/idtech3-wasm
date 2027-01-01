//! Deterministic waits and the caller's randomness (slice 8b).
//!
//! Oracle: `oracle::next_think` and `oracle::think_fires`
//! (`Use_Target_Delay`, `multi_trigger`, `func_timer_think`,
//! `G_RunThink`; `random()`/`crandom()` in `q_shared.h`, f32).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8b: stock_next_think equals oracle::next_think bit for bit over a sweep of level times (0, 1, 2^24-1, 2^24+1, i32::MAX-5000), waits, randoms and all 32768 rand values"]
fn stock_next_think_matches_qvm_f32() {}

#[test]
#[ignore = "fill 8b: StockRand through crandom_stock equals 2*((rand()&0x7fff)/32767f - 0.5) in f32 for the first 100k draws"]
fn crandom_stock_matches_q_shared() {}

#[test]
#[ignore = "fill 8b: random 1 >= wait 1 clamps to 1 - 100 = -99 (FRAMETIME ms from seconds), as SP_func_timer"]
fn stock_clamp_random_keeps_frametime_quirk() {}

#[test]
#[ignore = "fill 8b: draw_range over u32 0 and u32::MAX hits min and max; i32::MIN..=i32::MAX does not overflow; same seed same draws"]
fn draw_range_inclusive_and_reproducible() {}

#[test]
#[ignore = "fill 8b: wait_ms 250 with ticks every 50, 33 and 100 ms resumes at the first tick time >= start+250 (oracle::think_fires)"]
fn waits_fire_on_first_tick_at_or_after_due() {}

#[test]
#[ignore = "fill 8b: wait_ms 0 resumes on the next tick, never in the same one"]
fn wait_zero_yields_one_tick() {}

#[test]
#[ignore = "fill 8b: three cursors due at the same ms resume first-scheduled first"]
fn equal_due_times_fire_in_schedule_order() {}

#[test]
#[ignore = "fill 8b: schedule into a full TimerQueue returns Err(item); nothing evicted; len stays capacity"]
fn timer_queue_full_hands_item_back() {}

#[test]
#[ignore = "fill 8b: the same map, seed and tick times draw the same sequence of values; adding a pick_one earlier shifts later draws exactly by one"]
fn draw_order_is_step_order() {}

#[test]
#[ignore = "fill 8b: game-built target_delay (WaitStock{1.5,0.25} then emit use to targets) fires the door at oracle::next_think's time under StockRand"]
fn stock_delay_sequence_matches_target_delay() {}

#[test]
#[ignore = "fill 8b: game-built func_timer (emit, WaitStock, self-emit) fires at stock times for 20 periods and toggles off on a second use (register guard)"]
fn stock_func_timer_sequence_matches() {}

#[test]
#[ignore = "fill 8b: retrigger during the wait is ignored (OnBusy::Ignore), rearms at oracle::next_think's time; wait -1 one-shot"]
fn stock_trigger_multiple_wait_matches() {}
