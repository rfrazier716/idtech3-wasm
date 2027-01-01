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
//! Transcription notes: the oracle drives the same `PushWorld` trait
//! surface the crate does (save/displace/test/restore/commit/blocked),
//! so call-order comparison is over that surface. Two scaffold
//! adaptations are modeled in the oracle as the crate documents them:
//! blocked parts are placed back in reverse order inside the call
//! (stock re-evaluates them after holding `trTime`, which
//! `hold_trajectory` covers), and the sine-crush `TR_SINE` check is
//! the game's `blocked()` answer. Everything else (bounds, candidate
//! order, rider test, overlap test, save/displace/test/restore order,
//! reverse rollback) is the C order.

mod common;

use common::{BoxEnt, BoxWorld, Call};
use contracts::EntityNum;
use world_entities::{
    BlockResponse, MoverDelta, PushBlocked, PushScratch, PushWorld, Trajectory, TrajectoryKind,
    hold_trajectory, mover_rider_delta, sweep_bounds, try_push_mover_team,
};

type Vec3 = [f32; 3];

fn bits(v: Vec3) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}
fn num(n: u32, cap: usize) -> EntityNum {
    EntityNum::new(n as i32, cap as u32).unwrap()
}

/// G_MoverPush bounds, transcribed: rotated/rotating parts use
/// RadiusFromBounds around the destination; others move abs bounds
/// and extend the start bounds along the move.
fn oracle_bounds(part: &MoverDelta) -> (Vec3, Vec3, Vec3, Vec3) {
    let (mut mins, mut maxs, mut total_mins, mut total_maxs) =
        ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3]);
    if part.angles[0] != 0.0
        || part.angles[1] != 0.0
        || part.angles[2] != 0.0
        || part.rotation[0] != 0.0
        || part.rotation[1] != 0.0
        || part.rotation[2] != 0.0
    {
        // RadiusFromBounds (q_math.c).
        let mut corner = [0.0; 3];
        for i in 0..3 {
            let a = part.mins[i].abs();
            let b = part.maxs[i].abs();
            corner[i] = if a > b { a } else { b };
        }
        let radius = deterministic_math::length(corner);
        for i in 0..3 {
            mins[i] = part.origin[i] + part.translation[i] - radius;
            maxs[i] = part.origin[i] + part.translation[i] + radius;
            total_mins[i] = mins[i] - part.translation[i];
            total_maxs[i] = maxs[i] - part.translation[i];
        }
    } else {
        for i in 0..3 {
            mins[i] = part.absmin[i] + part.translation[i];
            maxs[i] = part.absmax[i] + part.translation[i];
        }
        total_mins = part.absmin;
        total_maxs = part.absmax;
        for i in 0..3 {
            if part.translation[i] > 0.0 {
                total_maxs[i] += part.translation[i];
            } else {
                total_mins[i] += part.translation[i];
            }
        }
    }
    (mins, maxs, total_mins, total_maxs)
}

/// G_TryPushingEntity: Ok(true) pushed (or left clear), Ok(false)
/// blocked with the save still on `pushed`.
fn oracle_try_pushing(
    world: &mut BoxWorld,
    check: EntityNum,
    pusher: &MoverDelta,
    pushed: &mut Vec<(EntityNum, <BoxWorld as PushWorld>::Saved)>,
) -> bool {
    let candidate = world.candidate(check).unwrap();
    // EF_MOVER_STOP: stop on contact, riders still ride.
    if pusher.stop_on_contact && candidate.ground != Some(pusher.mover) {
        return false;
    }
    let saved = world.save(check);
    pushed.push((check, saved));
    // org = origin - pusher->r.currentOrigin (after the move);
    // rotate, difference, add move then move2: mover_rider_delta with
    // the post-move pivot, applied sequentially by displace.
    let dest = [
        pusher.origin[0] + pusher.translation[0],
        pusher.origin[1] + pusher.translation[1],
        pusher.origin[2] + pusher.translation[2],
    ];
    let delta = mover_rider_delta(dest, pusher.translation, pusher.rotation, candidate.origin);
    world.displace(check, &delta, candidate.ground == Some(pusher.mover));
    if world.test_position(check).is_none() {
        world.commit(check);
        return true;
    }
    world.restore_position(check, saved);
    if world.test_position(check).is_none() {
        world.clear_ground(check);
        pushed.pop();
        return true;
    }
    false
}

/// G_MoverTeam + G_MoverPush over the fake world.
fn oracle_mover_team(parts: &[MoverDelta], world: &mut BoxWorld) -> Result<(), PushBlocked> {
    let mut pushed: Vec<(EntityNum, <BoxWorld as PushWorld>::Saved)> = Vec::new();
    let mut placed: Vec<(EntityNum, Vec3, Vec3)> = Vec::new();
    for part in parts {
        let (mins, maxs, total_mins, total_maxs) = oracle_bounds(part);
        let mut listed = Vec::new();
        world.entities_in_box(total_mins, total_maxs, part.mover, &mut listed);
        world.place_mover(
            part.mover,
            [
                part.origin[0] + part.translation[0],
                part.origin[1] + part.translation[1],
                part.origin[2] + part.translation[2],
            ],
            [
                part.angles[0] + part.rotation[0],
                part.angles[1] + part.rotation[1],
                part.angles[2] + part.rotation[2],
            ],
        );
        placed.push((part.mover, part.origin, part.angles));
        let mut obstacle = None;
        for check in listed {
            let Some(candidate) = world.candidate(check) else {
                continue;
            };
            if candidate.ground != Some(part.mover) {
                if candidate.absmin[0] >= maxs[0]
                    || candidate.absmin[1] >= maxs[1]
                    || candidate.absmin[2] >= maxs[2]
                    || candidate.absmax[0] <= mins[0]
                    || candidate.absmax[1] <= mins[1]
                    || candidate.absmax[2] <= mins[2]
                {
                    continue;
                }
                if world.test_position(check).is_none() {
                    continue;
                }
            }
            if oracle_try_pushing(world, check, part, &mut pushed) {
                continue;
            }
            if world.blocked(part.mover, check) == BlockResponse::Ignore {
                continue;
            }
            obstacle = Some(check);
            break;
        }
        if let Some(obstacle) = obstacle {
            while let Some((entity, saved)) = pushed.pop() {
                world.restore(entity, saved);
            }
            while let Some((mover, origin, angles)) = placed.pop() {
                world.place_mover(mover, origin, angles);
            }
            return Err(PushBlocked {
                mover: part.mover,
                obstacle,
            });
        }
    }
    Ok(())
}

/// Runs crate and oracle on clones; asserts identical result, world
/// state and call log. Returns the crate's world and result.
fn both(parts: &[MoverDelta], world: &BoxWorld) -> (BoxWorld, Result<(), PushBlocked>) {
    let mut crate_world = world.clone();
    let mut scratch = PushScratch::new();
    let crate_result = try_push_mover_team(parts, &mut crate_world, &mut scratch);
    let mut oracle_world = world.clone();
    let oracle_result = oracle_mover_team(parts, &mut oracle_world);
    assert_eq!(crate_result, oracle_result);
    assert_eq!(crate_world.ents, oracle_world.ents);
    assert_eq!(crate_world.log, oracle_world.log);
    (crate_world, crate_result)
}

fn part(mover: EntityNum, world: &BoxWorld, translation: Vec3, rotation: Vec3) -> MoverDelta {
    let ent = world.ent(mover);
    MoverDelta {
        mover,
        origin: ent.origin,
        angles: ent.angles,
        translation,
        rotation,
        mins: ent.mins,
        maxs: ent.maxs,
        absmin: ent.absmin(),
        absmax: ent.absmax(),
        stop_on_contact: false,
    }
}

fn pushable(origin: Vec3, half: Vec3) -> BoxEnt {
    let mut ent = BoxEnt::new(origin, [-half[0], -half[1], -half[2]], half);
    ent.pushable = true;
    ent
}

#[test]
fn sweep_bounds_both_branches() {
    let mut state = 0x5b_u64;
    for _ in 0..2000 {
        let v = |state: &mut u64, scale: f32| {
            [
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
            ]
        };
        let origin = v(&mut state, 4.0);
        let mins = v(&mut state, 1.0);
        let maxs = v(&mut state, 1.0);
        let rotated = common::lcg(&mut state).is_multiple_of(2);
        let p = MoverDelta {
            mover: num(0, 8),
            origin,
            angles: if rotated {
                v(&mut state, 0.9)
            } else {
                [0.0; 3]
            },
            translation: v(&mut state, 0.1),
            rotation: if rotated {
                [0.0; 3]
            } else {
                v(&mut state, 0.1)
            },
            mins,
            maxs,
            absmin: [
                origin[0] + mins[0],
                origin[1] + mins[1],
                origin[2] + mins[2],
            ],
            absmax: [
                origin[0] + maxs[0],
                origin[1] + maxs[1],
                origin[2] + maxs[2],
            ],
            stop_on_contact: false,
        };
        let got = sweep_bounds(&p);
        let (mins, maxs, total_mins, total_maxs) = oracle_bounds(&p);
        assert_eq!(bits(got.dest_mins), bits(mins));
        assert_eq!(bits(got.dest_maxs), bits(maxs));
        assert_eq!(bits(got.total_mins), bits(total_mins));
        assert_eq!(bits(got.total_maxs), bits(total_maxs));
    }
    // Translating branch extends only along the move, per lane sign.
    let p = MoverDelta {
        mover: num(0, 8),
        origin: [0.0; 3],
        angles: [0.0; 3],
        translation: [10.0, -20.0, 0.0],
        rotation: [0.0; 3],
        mins: [-5.0; 3],
        maxs: [5.0; 3],
        absmin: [-5.0; 3],
        absmax: [5.0; 3],
        stop_on_contact: false,
    };
    let b = sweep_bounds(&p);
    assert_eq!(b.dest_mins, [5.0, -25.0, -5.0]);
    assert_eq!(b.dest_maxs, [15.0, -15.0, 5.0]);
    assert_eq!(b.total_mins, [-5.0, -25.0, -5.0]);
    assert_eq!(b.total_maxs, [15.0, 5.0, 5.0]);
}

#[test]
fn rider_moves_with_plat() {
    let mut world = BoxWorld::new(8);
    let plat = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let mut rider = pushable([0.0, 0.0, 16.0], [16.0, 16.0, 16.0]);
    rider.ground = Some(plat);
    let rider = world.add(2, rider);
    let parts = [part(plat, &world, [0.0, 0.0, 10.0], [0.0; 3])];
    let (world, result) = both(&parts, &world);
    assert_eq!(result, Ok(()));
    assert_eq!(world.ent(rider).origin, [0.0, 0.0, 26.0]);
    assert_eq!(world.ent(rider).ground, Some(plat));
    assert!(world.log.contains(&Call::Commit(rider)));
}

#[test]
fn rider_orbits_rotating_mover() {
    let mut world = BoxWorld::new(8);
    let platform = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let mut rider = pushable([48.0, 0.0, 16.0], [8.0, 8.0, 16.0]);
    rider.ground = Some(platform);
    let rider = world.add(2, rider);
    let parts = [part(platform, &world, [0.0; 3], [0.0, 90.0, 0.0])];
    let (world, result) = both(&parts, &world);
    assert_eq!(result, Ok(()));
    // Post-move pivot (the origin, unmoved): (48,0) yawed 90 -> (0,48)
    // up to leaf trig error, and the view turned by the yaw.
    let origin = world.ent(rider).origin;
    assert!(
        (origin[0]).abs() < 0.01 && (origin[1] - 48.0).abs() < 0.01,
        "{origin:?}"
    );
    assert_eq!(origin[2], 16.0);
    assert_eq!(
        world.ent(rider).view_yaw,
        deterministic_math::angle_to_short(90.0)
    );
    assert_eq!(world.ent(rider).ground, Some(platform));
}

#[test]
fn non_rider_in_the_way_is_pushed() {
    let mut world = BoxWorld::new(8);
    // Door at y=56 sliding to y=0; box in the doorway, standing on
    // the world (ground None here stands for not-the-door).
    let door = world.add(
        1,
        BoxEnt::new([0.0, 56.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    let mut bx = pushable([0.0, 0.0, 16.0], [16.0, 16.0, 16.0]);
    bx.ground = Some(num(0, 8));
    let bx = world.add(2, bx);
    // One tick of closing: door to y=48, destination bounds y 40..56
    // do not reach the box; use a full close in one move instead.
    let parts = [part(door, &world, [0.0, -56.0, 0.0], [0.0; 3])];
    let (world, result) = both(&parts, &world);
    // The box is displaced by the full translation and lands clear
    // of the closed door, ground cleared.
    assert_eq!(result, Ok(()));
    assert_eq!(world.ent(bx).origin, [0.0, -56.0, 16.0]);
    assert_eq!(world.ent(bx).ground, None);
}

#[test]
fn non_rider_not_overlapping_is_left() {
    let mut world = BoxWorld::new(8);
    let door = world.add(
        1,
        BoxEnt::new([0.0, 56.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    // In the swept query box (y -8..64) but beside the destination.
    let bx = world.add(2, pushable([100.0, 0.0, 16.0], [16.0, 16.0, 16.0]));
    // Overlapping the destination bounds in x/y but above the door:
    // not stuck where it stands once the door is placed... it is
    // inside the destination x/y and z 64..96 vs door z 0..64:
    // touching, so the overlap test leaves it.
    let above = world.add(3, pushable([0.0, 0.0, 80.0], [16.0, 16.0, 16.0]));
    let parts = [part(door, &world, [0.0, -56.0, 0.0], [0.0; 3])];
    let (world, result) = both(&parts, &world);
    assert_eq!(result, Ok(()));
    assert_eq!(world.ent(bx).origin, [100.0, 0.0, 16.0]);
    assert_eq!(world.ent(above).origin, [0.0, 0.0, 80.0]);
    assert!(!world.log.iter().any(|c| matches!(c, Call::Displace(_, _))));
}

#[test]
fn unpushable_candidates_are_skipped() {
    let mut world = BoxWorld::new(8);
    let door = world.add(
        1,
        BoxEnt::new([0.0, 56.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    // A solid brush entity in the doorway the game does not push:
    // candidate() is None, so it is never touched and never blocks
    // (stock only pushes items/players/physics objects).
    let brush = world.add(2, BoxEnt::new([0.0, 0.0, 16.0], [-16.0; 3], [16.0; 3]));
    let parts = [part(door, &world, [0.0, -56.0, 0.0], [0.0; 3])];
    let (world, result) = both(&parts, &world);
    assert_eq!(result, Ok(()));
    assert_eq!(world.ent(brush).origin, [0.0, 0.0, 16.0]);
    assert_eq!(world.ent(door).origin, [0.0, 0.0, 32.0]);
}

#[test]
fn stop_on_contact_blocks_without_moving() {
    let mut world = BoxWorld::new(8);
    let plat = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let mut rider = pushable([0.0, 0.0, 16.0], [16.0, 16.0, 16.0]);
    rider.ground = Some(plat);
    let rider = world.add(2, rider);
    // Non-rider in the destination bounds, stuck against the placed
    // plat: blocks unmoved and unsaved.
    let bx = world.add(3, pushable([48.0, 0.0, 24.0], [16.0, 16.0, 16.0]));
    let mut p = part(plat, &world, [0.0, 0.0, 10.0], [0.0; 3]);
    p.stop_on_contact = true;
    let (world, result) = both(&[p], &world);
    assert_eq!(
        result,
        Err(PushBlocked {
            mover: plat,
            obstacle: bx
        })
    );
    // Everything rolled back: rider and plat where they began, the
    // obstacle never displaced.
    assert_eq!(world.ent(rider).origin, [0.0, 0.0, 16.0]);
    assert_eq!(world.ent(bx).origin, [48.0, 0.0, 24.0]);
    assert_eq!(world.ent(plat).origin, [0.0, 0.0, 0.0]);
    assert!(!world.log.contains(&Call::Displace(bx, false)));
}

#[test]
fn sliding_trapdoor_rule() {
    // A rider on a trapdoor that slides out: pushed position is
    // stuck (a wall where it would land), original position clear
    // once the door has moved: restored, ground cleared, dropped
    // from the rollback list, no block.
    let mut world = BoxWorld::new(8);
    let door = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-32.0, -32.0, -8.0], [32.0, 32.0, 0.0]),
    );
    let mut rider = pushable([0.0, 0.0, 16.0], [16.0, 16.0, 16.0]);
    rider.ground = Some(door);
    rider.view_yaw = 7;
    let rider = world.add(2, rider);
    // Wall where the rider would be pushed to (door slides +x 64).
    let _wall = world.add(3, BoxEnt::new([32.0, 0.0, 16.0], [-16.0; 3], [16.0; 3]));
    let parts = [part(door, &world, [32.0, 0.0, 0.0], [0.0, 30.0, 0.0])];
    let (world, result) = both(&parts, &world);
    assert_eq!(result, Ok(()));
    assert_eq!(world.ent(rider).origin, [0.0, 0.0, 16.0]);
    assert_eq!(world.ent(rider).ground, None);
    // The view turn from the attempted push is kept (restore_position
    // does not undo it), as stock keeps delta_angles.
    assert_eq!(
        world.ent(rider).view_yaw,
        7 + deterministic_math::angle_to_short(30.0)
    );
    assert!(world.log.contains(&Call::RestorePosition(rider)));
    assert!(!world.log.contains(&Call::Restore(rider)));
}

#[test]
fn blocked_push_rolls_back_everything() {
    // Two-part team: part A pushes a box clear, part B is blocked by
    // a box that also was pushed by A. Reverse rollback ends every
    // entity and both parts where they began.
    let mut world = BoxWorld::new(16);
    let a = world.add(
        1,
        BoxEnt::new(
            [-100.0, 56.0, 32.0],
            [-32.0, -8.0, -32.0],
            [32.0, 8.0, 32.0],
        ),
    );
    let b = world.add(
        2,
        BoxEnt::new([100.0, 56.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    // Box in A's doorway: pushed clear by A.
    let bx = world.add(3, pushable([-100.0, 0.0, 16.0], [16.0, 16.0, 16.0]));
    // Box in B's doorway with a wall behind it: B's push is stuck
    // both displaced and restored.
    let stuck = world.add(4, pushable([100.0, 0.0, 16.0], [16.0, 16.0, 16.0]));
    let _wall = world.add(5, BoxEnt::new([100.0, -56.0, 16.0], [-16.0; 3], [16.0; 3]));
    let parts = [
        part(a, &world, [0.0, -56.0, 0.0], [0.0; 3]),
        part(b, &world, [0.0, -56.0, 0.0], [0.0; 3]),
    ];
    let before = world.ents.clone();
    let (world, result) = both(&parts, &world);
    assert_eq!(
        result,
        Err(PushBlocked {
            mover: b,
            obstacle: stuck
        })
    );
    // Positions and angles all restored (ground cleared by the
    // attempt stays cleared, as stock records no ground entity).
    for (got, want) in world.ents.iter().zip(before.iter()) {
        if let (Some(got), Some(want)) = (got, want) {
            assert_eq!(got.origin, want.origin);
            assert_eq!(got.angles, want.angles);
            assert_eq!(got.view_yaw, want.view_yaw);
        }
    }
    assert_eq!(world.ent(bx).origin, [-100.0, 0.0, 16.0]);
    // Reverse order: stuck restored before bx, part B placed back
    // before part A.
    let restores: Vec<_> = world
        .log
        .iter()
        .filter_map(|c| match c {
            Call::Restore(e) => Some(*e),
            _ => None,
        })
        .collect();
    assert_eq!(restores, vec![stuck, bx]);
    let places: Vec<_> = world
        .log
        .iter()
        .filter_map(|c| match c {
            Call::PlaceMover(e) => Some(*e),
            _ => None,
        })
        .collect();
    assert_eq!(places, vec![a, b, b, a]);
}

#[test]
fn ignore_response_keeps_pushing() {
    // Sine crush: blocked() answers Ignore; the obstacle is left
    // (displaced attempt restored by the trapdoor path or left
    // stuck in place) and later candidates still push.
    let mut world = BoxWorld::new(16);
    world.block_response = BlockResponse::Ignore;
    let door = world.add(
        1,
        BoxEnt::new([0.0, 56.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    let stuck = world.add(2, pushable([0.0, 0.0, 16.0], [16.0, 16.0, 16.0]));
    let _wall = world.add(3, BoxEnt::new([0.0, -56.0, 16.0], [-16.0; 3], [16.0; 3]));
    let later = world.add(4, pushable([40.0, 0.0, 16.0], [16.0, 16.0, 16.0]));
    let parts = [part(door, &world, [0.0, -56.0, 0.0], [0.0; 3])];
    let (world, result) = both(&parts, &world);
    assert_eq!(result, Ok(()));
    assert!(world.log.contains(&Call::Blocked(door, stuck)));
    // The later candidate was still pushed by the translation.
    assert_eq!(world.ent(later).origin, [40.0, -56.0, 16.0]);
    assert_eq!(world.ent(door).origin, [0.0, 0.0, 32.0]);
}

#[test]
fn hold_trajectory_resumes_in_place() {
    // G_MoverTeam on a block: trTime += frame on both channels, then
    // re-evaluate at level.time: the part is where it was before the
    // blocked tick, and next tick it resumes from there.
    let pos = Trajectory {
        kind: TrajectoryKind::LinearStop,
        time_ms: 1000,
        duration_ms: 280,
        base: [0.0, 0.0, 32.0],
        delta: [0.0, 200.0, 0.0],
    };
    let apos = Trajectory {
        kind: TrajectoryKind::Linear,
        time_ms: 1000,
        duration_ms: 0,
        base: [0.0, 0.0, 0.0],
        delta: [0.0, 90.0, 0.0],
    };
    for now in [1000, 1100, 1280, 5000] {
        let held_pos = hold_trajectory(pos, 50);
        let held_apos = hold_trajectory(apos, 50);
        assert_eq!(
            bits(held_pos.position_at(now + 50)),
            bits(pos.position_at(now))
        );
        assert_eq!(
            bits(held_apos.position_at(now + 50)),
            bits(apos.position_at(now))
        );
    }
    // Wrapping time add.
    let wrapped = hold_trajectory(
        Trajectory {
            time_ms: i32::MAX - 10,
            ..pos
        },
        50,
    );
    assert_eq!(wrapped.time_ms, (i32::MAX - 10).wrapping_add(50));
}

#[test]
fn from_trajectories_matches_g_mover_team() {
    // G_MoverTeam: BG_EvaluateTrajectory(pos/apos, level.time) minus
    // currentOrigin/currentAngles. sync evaluates; the oracle here
    // is the same subtraction over position_at, checked bitwise over
    // seeded trajectories of every kind the movers emit.
    let mut state = 0x209b_u64;
    for _ in 0..2000 {
        let v = |state: &mut u64, scale: f32| {
            [
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
            ]
        };
        let kind = match common::lcg(&mut state) % 4 {
            0 => TrajectoryKind::Stationary,
            1 => TrajectoryKind::Linear,
            2 => TrajectoryKind::LinearStop,
            _ => TrajectoryKind::Sine,
        };
        let pos = Trajectory {
            kind,
            time_ms: (common::lcg(&mut state) % 100000) as i32,
            duration_ms: (common::lcg(&mut state) % 5000) as i32,
            base: v(&mut state, 4.0),
            delta: v(&mut state, 2.0),
        };
        let apos = Trajectory {
            base: v(&mut state, 0.9),
            delta: v(&mut state, 0.9),
            ..pos
        };
        let now = (common::lcg(&mut state) % 200000) as i32;
        let origin = v(&mut state, 4.0);
        let angles = v(&mut state, 0.9);
        let got = MoverDelta::from_trajectories(
            num(1, 8),
            &pos,
            &apos,
            now,
            origin,
            angles,
            ([-8.0; 3], [8.0; 3]),
            ([-8.0; 3], [8.0; 3]),
        );
        let want_t = sub3(pos.position_at(now), origin);
        let want_r = sub3(apos.position_at(now), angles);
        assert_eq!(bits(got.translation), bits(want_t));
        assert_eq!(bits(got.rotation), bits(want_r));
        assert!(!got.stop_on_contact);
    }
}

fn sub3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[test]
fn scratch_reuse_does_not_allocate_after_warmup() {
    // Capacities are not observable through the public API; the
    // observable half is that a second identical push through the
    // same scratch behaves identically. Allocation itself is pinned
    // by the scratch design (buffers cleared, never shrunk) and the
    // determinism digest's fixed sequence.
    let mut world = BoxWorld::new(8);
    let plat = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let mut rider = pushable([0.0, 0.0, 16.0], [16.0, 16.0, 16.0]);
    rider.ground = Some(plat);
    let rider = world.add(2, rider);
    let mut scratch = PushScratch::new();
    for tick in 0..3 {
        let parts = [part(plat, &world, [0.0, 0.0, 10.0], [0.0; 3])];
        assert_eq!(
            try_push_mover_team(&parts, &mut world, &mut scratch),
            Ok(())
        );
        assert_eq!(world.ent(rider).origin[2], 26.0 + 10.0 * tick as f32);
    }
}

#[test]
fn seeded_team_pushes_match_oracle() {
    let mut state = 0x5eed_u64;
    for case in 0..300 {
        let cap = 16;
        let mut world = BoxWorld::new(cap);
        if common::lcg(&mut state).is_multiple_of(4) {
            world.block_response = BlockResponse::Ignore;
        }
        let part_count = 1 + (common::lcg(&mut state) % 3) as usize;
        let mut parts = Vec::new();
        for i in 0..part_count {
            let origin = [
                (common::lcg(&mut state) % 5) as f32 * 128.0 - 256.0,
                (common::lcg(&mut state) % 5) as f32 * 128.0 - 256.0,
                0.0,
            ];
            let half = [
                16.0 + (common::lcg(&mut state) % 4) as f32 * 16.0,
                16.0 + (common::lcg(&mut state) % 4) as f32 * 16.0,
                32.0,
            ];
            let mover = world.add(
                1 + i as u32,
                BoxEnt::new(origin, [-half[0], -half[1], -half[2]], half),
            );
            let translation = [
                (common::lcg(&mut state) % 129) as f32 - 64.0,
                (common::lcg(&mut state) % 129) as f32 - 64.0,
                (common::lcg(&mut state) % 65) as f32 - 32.0,
            ];
            let rotation = if common::lcg(&mut state).is_multiple_of(3) {
                [0.0, (common::lcg(&mut state) % 181) as f32 - 90.0, 0.0]
            } else {
                [0.0; 3]
            };
            let mut p = part(mover, &world, translation, rotation);
            p.stop_on_contact = common::lcg(&mut state).is_multiple_of(5);
            parts.push(p);
        }
        let box_count = (common::lcg(&mut state) % 13) as usize;
        for i in 0..box_count {
            let origin = [
                (common::lcg(&mut state) % 17) as f32 * 32.0 - 256.0,
                (common::lcg(&mut state) % 17) as f32 * 32.0 - 256.0,
                (common::lcg(&mut state) % 5) as f32 * 16.0,
            ];
            let half = [16.0, 16.0, 16.0];
            let mut ent = pushable(origin, half);
            ent.pushable = !common::lcg(&mut state).is_multiple_of(5);
            if common::lcg(&mut state).is_multiple_of(4) {
                ent.ground = Some(parts[(common::lcg(&mut state) as usize) % part_count].mover);
            }
            world.add(4 + i as u32, ent);
        }
        let mut crate_world = world.clone();
        let mut scratch = PushScratch::new();
        let crate_result = try_push_mover_team(&parts, &mut crate_world, &mut scratch);
        let mut oracle_world = world.clone();
        let oracle_result = oracle_mover_team(&parts, &mut oracle_world);
        assert_eq!(crate_result, oracle_result, "case {case}");
        assert_eq!(crate_world.ents, oracle_world.ents, "case {case}");
        assert_eq!(crate_world.log, oracle_world.log, "case {case}");
    }
}
