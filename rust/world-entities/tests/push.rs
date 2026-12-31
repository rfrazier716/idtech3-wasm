//! Atomic team pushing with rollback.
//!
//! Oracle: `oracle_mover_team` in this file transcribes `G_MoverTeam`,
//! `G_MoverPush` (non-MISSIONPACK), `G_TryPushingEntity` and
//! `G_TestEntityPosition` from `engine/code/game/g_mover.c` over the
//! same fake world (common::BoxWorld: axis-aligned boxes, a box-overlap
//! trace standing in for `trap_Trace` start-solid), with its own
//! `pushed[]` list. Each case runs the oracle and the crate on clones
//! of one world and compares every entity's state, the order of world
//! calls, and the result.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 5b: translating part: abs bounds moved and extended per lane; rotated or rotating part: RadiusFromBounds cube; equal to the oracle bits"]
fn sweep_bounds_both_branches() {}

#[test]
#[ignore = "fill 5b: a box standing on a rising plat moves up by the translation and is committed; ground kept"]
fn rider_moves_with_plat() {}

#[test]
#[ignore = "fill 5b: a box riding a yawing platform is displaced by mover_rider_delta about the post-move origin and turned by yaw"]
fn rider_orbits_rotating_mover() {}

#[test]
#[ignore = "fill 5b: a door sliding into a box pushes it along and clears its ground"]
fn non_rider_in_the_way_is_pushed() {}

#[test]
#[ignore = "fill 5b: a candidate in the query box but outside the destination bounds, or not stuck, is never saved or moved"]
fn non_rider_not_overlapping_is_left() {}

#[test]
#[ignore = "fill 5b: candidate None (game policy) is never touched"]
fn unpushable_candidates_are_skipped() {}

#[test]
#[ignore = "fill 5b: EF_MOVER_STOP part: non-rider blocks unmoved and unsaved; a rider still rides"]
fn stop_on_contact_blocks_without_moving() {}

#[test]
#[ignore = "fill 5b: pushed position stuck, original clear: entity restored to its position (view turn kept), ground cleared, dropped from the rollback list, no block"]
fn sliding_trapdoor_rule() {}

#[test]
#[ignore = "fill 5b: second part blocked: every pushed entity restored in reverse (an entity pushed by both parts ends at its start), parts placed back in reverse, PushBlocked names part and obstacle"]
fn blocked_push_rolls_back_everything() {}

#[test]
#[ignore = "fill 5b: blocked() answers Ignore (sine crush): obstacle left, later candidates pushed, Ok"]
fn ignore_response_keeps_pushing() {}

#[test]
#[ignore = "fill 5b: after a block, hold_trajectory by the frame on both channels: position at the next tick equals the position before the block, as G_MoverTeam's re-evaluation"]
fn hold_trajectory_resumes_in_place() {}

#[test]
#[ignore = "fill 5b: translation and rotation from sync position_at for both channels equal the oracle's move and amove"]
fn from_trajectories_matches_g_mover_team() {}

#[test]
#[ignore = "fill 5b: second identical push leaves scratch capacities unchanged"]
fn scratch_reuse_does_not_allocate_after_warmup() {}

#[test]
#[ignore = "fill 5b: seeded worlds of 1-3 part teams and 0-12 boxes, random moves and rotations: final world state, call order and result equal the oracle"]
fn seeded_team_pushes_match_oracle() {}
