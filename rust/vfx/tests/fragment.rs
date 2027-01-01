//! Fragment motion and bounce.
//!
//! Oracle: `oracle_add_fragment` transcribes `CG_AddFragment` and
//! `CG_ReflectVelocity` (`engine/code/cgame/cg_localents.c`) with
//! `BG_EvaluateTrajectory`/`BG_EvaluateTrajectoryDelta` for
//! `TR_GRAVITY` and `TR_LINEAR` (`engine/code/game/bg_misc.c`), in
//! f32, over the same `PlaneWorld` trace, minus the game-policy arms
//! (blood trail, marks, sounds, nodrop, sink, tumble). It returns the
//! stock `le->pos` and `refEntity.origin` after each frame.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: clear traces: Moved { origin } equals trajectory position_at(now) every frame, independent of frame_ms (closed form, not integration)"]
fn free_flight_follows_the_trajectory() {}

#[test]
#[ignore = "fill: seeded gravity fragments over a floor and tilted planes at frame times 8, 16, 33 and 50 ms: pos, drawn origin and resting state equal the oracle after every frame, bit for bit"]
fn seeded_drops_match_stock_frame_by_frame() {}

#[test]
#[ignore = "fill: hit time ((now - frame) as f32 + frame as f32 * fraction) as i32 at large server times past 2^24 ms: reflected velocity equals the oracle bits (precision loss kept)"]
fn hit_time_truncates_like_stock() {}

#[test]
#[ignore = "fill: seeded velocity, unit normal and bounce factor: reflect_velocity equals VectorMA(v, -2*dot, n) then VectorScale bits"]
fn reflect_velocity_matches_stock() {}

#[test]
#[ignore = "fill: all_solid stops; up-facing plane with vz < rest_speed stops; vz < -frame_ms * vz stops; down-facing or wall planes never stop: each against the oracle"]
fn stop_rule_matches_stock() {}

#[test]
#[ignore = "fill: Bounced frame and Resting frames report no new origin: the drawn origin stays the last free-flight origin (stock rests slightly above the surface)"]
fn bounce_keeps_drawn_origin() {}

#[test]
#[ignore = "fill: after a bounce: pos.base == trace.end_pos, pos.time_ms == now, kind unchanged (Stationary when stopped), delta the reflected velocity"]
fn trajectory_restarts_at_hit_point() {}

#[test]
#[ignore = "fill: a resting fragment steps with zero trace calls"]
fn resting_makes_no_trace() {}

#[test]
#[ignore = "fill: BounceParams with up [0, 0, -1] (ceiling) and rest_speed 100: stop decisions follow the given up, the stock arms equal STOCK when up is +z"]
fn custom_up_and_rest_speed() {}

#[test]
#[ignore = "fill: the trace closure answers Err: step_fragment answers that Err and frag is unchanged"]
fn trace_error_leaves_fragment_unchanged() {}

#[test]
#[ignore = "fill: Bounced carries the closure's TraceResult unchanged (contents, surface flags, entity) for the game's nodrop/mark/sound policy"]
fn bounced_hands_back_the_whole_trace() {}
