//! Mover state machines.
//!
//! Oracles in this file transcribe `engine/code/game/g_mover.c`:
//! `oracle_init_mover` (duration), `oracle_door_pos2` (`SP_func_door`),
//! `oracle_set_mover_state`, `oracle_use_binary_mover`,
//! `oracle_reached_binary_mover` with the `G_RunThink` think-time rule
//! (`engine/code/game/g_main.c`), `oracle_reached_train` with
//! `Think_BeginMoving`, and the `SP_func_rotating`, `SP_func_bobbing`
//! and `SP_func_pendulum` trajectory setup, all f32 (QVM). A scripted
//! tick driver runs the C model and the crate side by side and compares
//! trajectories (as `sync::Trajectory`) and arrivals every tick.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 5b: distances and speeds including speed 0 (counts as 100), tiny distance (1), huge, negative, NaN: equal to the oracle"]
fn duration_matches_init_mover() {}

#[test]
#[ignore = "fill 5b: seeded movedirs, bounds and lips: bit-identical to the oracle"]
fn door_pos2_matches_sp_func_door() {}

#[test]
#[ignore = "fill 5b: each of the four states at several times: kind, time, duration, base and delta bits equal the oracle's s.pos"]
fn set_state_trajectories_match() {}

#[test]
#[ignore = "fill 5b: activate at rest starts 1to2 at now + 50; arrives Pos2 at start + duration only with team_moved; returns at arrival + wait; arrives Pos1"]
fn open_wait_close_cycle() {}

#[test]
#[ignore = "fill 5b: has_arrived true but team_moved false: no arrival, state unchanged; next successful tick arrives"]
fn arrival_needs_a_successful_push() {}

#[test]
#[ignore = "fill 5b: activate while 1to2 and while 2to1 at several fractions, including past the duration: at_ms and trajectory equal the oracle"]
fn reverse_part_way_matches_use_binary_mover() {}

#[test]
#[ignore = "fill 5b: return pushed to now + wait; think-time rule cancels a return at or before 0"]
fn activate_at_pos2_holds_open() {}

#[test]
#[ignore = "fill 5b: wait 0 returns in the same step as the arrival (update is the 2to1 trajectory); negative waits follow the think-time rule as the oracle does"]
fn zero_and_negative_wait() {}

#[test]
#[ignore = "fill 5b: leader activate returns state and at_ms; members with other durations set_state to it and match MatchTeam's per-member trajectories"]
fn team_members_follow_the_leader() {}

#[test]
#[ignore = "fill 5b: BinaryMover on Angles: same machine, updates name the Angles channel, deg/s duration"]
fn rotating_door_on_angles_channel() {}

#[test]
#[ignore = "fill 5b: 200 ticks of a scripted use/block/use sequence through the side-by-side driver: identical trajectories and arrivals each tick"]
fn scripted_door_matches_c_model_tick_by_tick() {}

#[test]
#[ignore = "fill 5b: corner speed, train speed, speed < 1 clamps to 1, duration < 1 becomes 1 with instant, wait holds stationary then begins LinearStop at the due tick"]
fn train_legs_match_reached_train() {}

#[test]
#[ignore = "fill 5b: three-corner loop from common: LegEnd each leg after a successful push; game starts the next leg; matches the oracle tick by tick"]
fn train_runs_a_corner_loop() {}

#[test]
#[ignore = "fill 5b: each axis: Linear on Angles, delta lane = speed, base angles kept"]
fn rotator_matches_sp_func_rotating() {}

#[test]
#[ignore = "fill 5b: axes, height, period, phase including 0, 0.25, 1: duration, time and delta equal the oracle; period 0 is stationary in sync"]
fn bobber_matches_sp_func_bobbing() {}

#[test]
#[ignore = "fill 5b: mins.z above and below -8, gravity 800 and 0: period_ms and Sine on roll equal the oracle"]
fn pendulum_period_and_trajectory_match() {}

#[test]
#[ignore = "fill 5b: bobber and pendulum evaluated hours in: sync reduces in integer time, position equals the first-period value"]
fn long_running_sine_movers_stay_periodic() {}
