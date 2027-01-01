//! Bounded registers and guards (slice 8b).
//!
//! No stock oracle: ET's Accum/GlobalAccum are what this replaces
//! (clean-room; GPL-3.0 code is never consulted as a template).

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8b: Add past max stays max, past min stays min; Add 1 on a register bounded at i32::MAX saturates, never wraps"]
fn add_saturates_at_bounds() {}

#[test]
#[ignore = "fill 8b: SetBit/ClearBit 0 and 31 change exactly that bit; Set on Bits stores the mask"]
fn bit_ops_touch_one_bit() {}

#[test]
#[ignore = "fill 8b: each Pred against boundary values; BitSet/BitClear at 0 and 31"]
fn predicates_cover_every_kind() {}

#[test]
#[ignore = "fill 8b: two doors running the same sequence keep separate flags rows"]
fn entity_rows_are_per_subject() {}

#[test]
#[ignore = "fill 8b: failed guard with else abort ends the cursor (aborted counted); with skip_to resumes at the label's step"]
fn guard_abort_and_skip_to() {}

#[test]
#[ignore = "fill 8b: branch taken skips to the label; not taken falls through"]
fn branch_if_jumps_forward_only() {}

#[test]
#[ignore = "fill 8b: wait_while stage < 2 holds across ticks; a game write_register(stage, 2) releases it on the next tick"]
fn wait_while_rechecks_each_tick() {}

#[test]
#[ignore = "fill 8b: write outside min..=max is OutOfRange, unknown reg UnknownRegister, entity reg for an unbound entity UnboundEntity"]
fn game_write_register_checks_bounds() {}

#[test]
#[ignore = "fill 8b: after ops and reset, every register reads its initial value and no cursor or wait survives"]
fn reset_restores_initial_values() {}
