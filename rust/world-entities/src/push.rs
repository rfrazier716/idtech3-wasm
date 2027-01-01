//! Atomic mover-team pushing with rollback.
//!
//! C is the spec: `G_MoverTeam`, `G_MoverPush`, `G_TryPushingEntity`
//! and `G_TestEntityPosition` in `engine/code/game/g_mover.c`. The game
//! supplies the world through [`PushWorld`] (its entity storage, the
//! engine's trace and box query through `contracts`, its own pushability
//! and blocking rules); this module owns only the order of operations
//! and the rollback.
//!
//! # One team move ([`try_push_mover_team`])
//!
//! For each part in order (the team leader first, as stock walks
//! `teamchain`):
//!
//! 1. Bounds ([`sweep_bounds`]): if the part is rotated or rotating,
//!    a cube of the bounds' radius around the origin at the destination,
//!    swept back over the move; otherwise the absolute bounds moved, and
//!    their union with the start.
//! 2. The part's candidates: [`PushWorld::entities_in_box`] over the
//!    swept bounds, excluding the part itself (stock unlinks it first).
//! 3. The part is placed at its destination ([`PushWorld::place_mover`]).
//! 4. Each candidate the game says is pushable ([`PushWorld::candidate`])
//!    is pushed if it rides the part (its ground entity is the part),
//!    or if its bounds overlap the destination bounds and it is stuck
//!    ([`PushWorld::test_position`]) where it stands. A push saves the
//!    entity ([`PushWorld::save`]) onto the scratch list, displaces it
//!    by [`crate::mover_rider_delta`] pivoting about the part's new
//!    origin ([`PushWorld::displace`]), and tests the new position:
//!    clear commits it; stuck puts it back where it was
//!    ([`PushWorld::restore_position`], position and angles only, the
//!    view turn kept, as stock) and, if that spot is clear, clears its
//!    ground entity and drops it from the list (stock: "sliding
//!    trapdoors"); stuck there too is a block. A part with
//!    `stop_on_contact` (stock `EF_MOVER_STOP`) blocks on every
//!    non-rider it would push, without moving or saving it.
//! 5. On a block the game decides ([`PushWorld::blocked`]):
//!    [`BlockResponse::Ignore`] goes on to the next candidate (stock
//!    sine movers crush and never stop; the damage is the game's, and
//!    dealing it inside the callback is stock order),
//!    [`BlockResponse::Stop`] fails the team. The callback runs
//!    before the rollback, where stock's `ent->blocked` runs after
//!    it, so a game answering `Stop` must apply its policy (damage,
//!    freeing the obstacle, reversing) only after
//!    [`try_push_mover_team`] returns `Err`; acting inside the
//!    callback would have the rollback restore an entity already
//!    killed or freed.
//!
//! On failure every saved entity is restored in reverse order
//! ([`PushWorld::restore`], so an entity pushed twice ends where it
//! began), then every placed part is put back where it was, in reverse
//! order, and [`PushBlocked`] names the part and the obstacle. The game
//! then holds the team (stores [`hold_trajectory`] of each part's
//! trajectories by the frame time, stock `G_MoverTeam`) and applies its
//! blocking policy (reverse, crush, damage) to the obstacle.
//!
//! The game's world must not change underneath a call except through
//! the callbacks; the callbacks must not call back into this module.

use crate::Vec3;
use crate::rider::RiderDelta;
use alloc::vec::Vec;
use contracts::EntityNum;
use sync::Trajectory;

/// One part of a mover team and the move it makes this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoverDelta {
    pub mover: EntityNum,
    /// Current origin and angles (stock `r.currentOrigin`,
    /// `r.currentAngles`), before the move.
    pub origin: Vec3,
    pub angles: Vec3,
    /// This tick's translation and angle change.
    pub translation: Vec3,
    pub rotation: Vec3,
    /// Local bounds (stock `r.mins`, `r.maxs`).
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Current absolute bounds (stock `r.absmin`, `r.absmax`).
    pub absmin: Vec3,
    pub absmax: Vec3,
    /// Block on contact instead of pushing non-riders (stock
    /// `EF_MOVER_STOP`).
    pub stop_on_contact: bool,
}

impl MoverDelta {
    /// The move that brings a part from where it is to where its
    /// trajectories put it at `now_ms`: `translation = pos(now) -
    /// origin`, `rotation = apos(now) - angles` (stock `G_MoverTeam`).
    #[allow(clippy::too_many_arguments)]
    pub fn from_trajectories(
        mover: EntityNum,
        pos: &Trajectory,
        apos: &Trajectory,
        now_ms: i32,
        origin: Vec3,
        angles: Vec3,
        bounds: (Vec3, Vec3),
        abs_bounds: (Vec3, Vec3),
    ) -> Self {
        // G_MoverTeam: evaluate both trajectories at level.time and
        // subtract the current origin/angles. stop_on_contact is the
        // game's flag (EF_MOVER_STOP), set on the result.
        MoverDelta {
            mover,
            origin,
            angles,
            translation: deterministic_math::sub(pos.position_at(now_ms), origin),
            rotation: deterministic_math::sub(apos.position_at(now_ms), angles),
            mins: bounds.0,
            maxs: bounds.1,
            absmin: abs_bounds.0,
            absmax: abs_bounds.1,
            stop_on_contact: false,
        }
    }
}

/// A part's destination bounds and its whole-move bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepBounds {
    pub dest_mins: Vec3,
    pub dest_maxs: Vec3,
    pub total_mins: Vec3,
    pub total_maxs: Vec3,
}

/// Stock `G_MoverPush` bounds. Rotated or rotating parts (any nonzero
/// `angles` or `rotation` lane) use the stock `RadiusFromBounds` of the
/// local bounds around the moved origin; the others move the absolute
/// bounds and extend the start bounds along each lane's move.
pub fn sweep_bounds(part: &MoverDelta) -> SweepBounds {
    // G_MoverPush, branch for branch, f32 throughout.
    let rotated = part
        .angles
        .iter()
        .chain(part.rotation.iter())
        .any(|lane| *lane != 0.0);
    let mut dest_mins = [0.0; 3];
    let mut dest_maxs = [0.0; 3];
    let mut total_mins = [0.0; 3];
    let mut total_maxs = [0.0; 3];
    if rotated {
        // RadiusFromBounds: corner[i] is the larger of |mins[i]| and
        // |maxs[i]| (a > b ? a : b), then VectorLength(corner).
        let mut corner = [0.0; 3];
        for i in 0..3 {
            let a = part.mins[i].abs();
            let b = part.maxs[i].abs();
            corner[i] = if a > b { a } else { b };
        }
        let radius = deterministic_math::length(corner);
        for i in 0..3 {
            dest_mins[i] = part.origin[i] + part.translation[i] - radius;
            dest_maxs[i] = part.origin[i] + part.translation[i] + radius;
            total_mins[i] = dest_mins[i] - part.translation[i];
            total_maxs[i] = dest_maxs[i] - part.translation[i];
        }
    } else {
        for i in 0..3 {
            dest_mins[i] = part.absmin[i] + part.translation[i];
            dest_maxs[i] = part.absmax[i] + part.translation[i];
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
    SweepBounds {
        dest_mins,
        dest_maxs,
        total_mins,
        total_maxs,
    }
}

/// What the game says about an entity found near a moving part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    /// The position pushing moves (stock: a client's `ps.origin`,
    /// otherwise `s.pos.trBase`).
    pub origin: Vec3,
    pub absmin: Vec3,
    pub absmax: Vec3,
    /// The entity it stands on, if any.
    pub ground: Option<EntityNum>,
}

/// The game's answer to a blocked push.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockResponse {
    /// The team cannot move this tick: roll everything back.
    Stop,
    /// Leave the obstacle and keep pushing (stock: sine movers, after
    /// crushing it).
    Ignore,
}

/// The team move failed: `mover` is the part that was blocked and
/// `obstacle` the entity that blocked it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PushBlocked {
    pub mover: EntityNum,
    pub obstacle: EntityNum,
}

/// The game's world, as team pushing needs it. Every game that pushes
/// implements it over its own entity storage; the stock mapping is on
/// each method.
pub trait PushWorld {
    /// What [`PushWorld::save`] records to undo a push: whatever the
    /// game moves when it displaces an entity (stock: position, angles
    /// and a client's yaw delta angle).
    type Saved: Copy;

    /// Appends to `out` every entity whose bounds touch `mins..maxs`,
    /// except `exclude` (stock `trap_EntitiesInBox` with the pusher
    /// unlinked). `out` arrives empty.
    fn entities_in_box(
        &mut self,
        mins: Vec3,
        maxs: Vec3,
        exclude: EntityNum,
        out: &mut Vec<EntityNum>,
    );

    /// Places a mover part at `origin` and `angles` and relinks it.
    fn place_mover(&mut self, mover: EntityNum, origin: Vec3, angles: Vec3);

    /// The entity's push-relevant state, or `None` if movers do not
    /// push it (stock pushes items, players and physics objects; that
    /// choice is the game's).
    fn candidate(&self, entity: EntityNum) -> Option<Candidate>;

    /// The entity's undo record.
    fn save(&self, entity: EntityNum) -> Self::Saved;

    /// Moves the entity by `delta` (stock: [`RiderDelta::apply_sequential`]
    /// on the pushed origin, a client's yaw delta angle turned by
    /// `angle_to_short(delta.yaw_deg)`). `riding` is false when the
    /// entity was not standing on the pushing part; stock then clears
    /// its ground entity.
    fn displace(&mut self, entity: EntityNum, delta: &RiderDelta, riding: bool);

    /// The entity blocking `entity` where it now stands, if any (stock
    /// `G_TestEntityPosition`: a zero-length trace of its bounds with
    /// its clip mask, start-solid names the blocker).
    fn test_position(&mut self, entity: EntityNum) -> Option<EntityNum>;

    /// Puts the entity's position and angles back from `saved`, leaving
    /// the rest (stock keeps the view turn here).
    fn restore_position(&mut self, entity: EntityNum, saved: Self::Saved);

    /// Undoes a push completely from `saved` and relinks the entity.
    fn restore(&mut self, entity: EntityNum, saved: Self::Saved);

    /// Clears the entity's ground entity.
    fn clear_ground(&mut self, entity: EntityNum);

    /// Accepts a push: the entity's current position becomes its moved
    /// position and it is relinked.
    fn commit(&mut self, entity: EntityNum);

    /// `obstacle` blocks `mover`; the game's blocking policy decides
    /// what happens to the team. This runs before any rollback
    /// (stock's `ent->blocked` runs after it): answering
    /// [`BlockResponse::Ignore`] may deal sine-mover crush damage
    /// here, as stock does, but a [`BlockResponse::Stop`] policy
    /// (damage, freeing, reversing) must wait until
    /// [`try_push_mover_team`] has returned `Err`, or the rollback
    /// restores an entity already killed or freed.
    fn blocked(&mut self, mover: EntityNum, obstacle: EntityNum) -> BlockResponse;
}

/// Reusable buffers for [`try_push_mover_team`]. Game-owned, kept
/// across ticks so a steady-state push does not allocate.
#[derive(Clone, Debug)]
pub struct PushScratch<S> {
    listed: Vec<EntityNum>,
    pushed: Vec<(EntityNum, S)>,
    placed: Vec<(EntityNum, Vec3, Vec3)>,
}

impl<S> PushScratch<S> {
    /// Empty buffers.
    pub fn new() -> Self {
        PushScratch {
            listed: Vec::new(),
            pushed: Vec::new(),
            placed: Vec::new(),
        }
    }
}

impl<S> Default for PushScratch<S> {
    fn default() -> Self {
        Self::new()
    }
}

/// Moves every part of a team, pushing what is in the way, all or
/// nothing (module docs give the order). `Ok` leaves every part at its
/// destination and every pushed entity committed; `Err` leaves the
/// world as it was before the call, except for whatever the game's own
/// [`PushWorld::blocked`] did and whatever its [`PushWorld::Saved`]
/// does not record (stock records no ground entity, so ground cleared
/// during the attempt stays cleared).
pub fn try_push_mover_team<W: PushWorld>(
    parts: &[MoverDelta],
    world: &mut W,
    scratch: &mut PushScratch<W::Saved>,
) -> Result<(), PushBlocked> {
    // G_MoverTeam's part loop with G_MoverPush and
    // G_TryPushingEntity inlined per part, in stock order. The
    // pushed list is the whole team's (stock's global pushed[]), so a
    // block on a later part rolls back earlier parts' pushes too.
    scratch.listed.clear();
    scratch.pushed.clear();
    scratch.placed.clear();
    for part in parts {
        let bounds = sweep_bounds(part);
        scratch.listed.clear();
        world.entities_in_box(
            bounds.total_mins,
            bounds.total_maxs,
            part.mover,
            &mut scratch.listed,
        );
        // Move the pusher to its final position.
        let dest_origin = deterministic_math::add(part.origin, part.translation);
        let dest_angles = deterministic_math::add(part.angles, part.rotation);
        world.place_mover(part.mover, dest_origin, dest_angles);
        scratch.placed.push((part.mover, part.origin, part.angles));

        let mut blocked_by = None;
        for index in 0..scratch.listed.len() {
            let entity = scratch.listed[index];
            // Only push what the game says is pushable.
            let Some(candidate) = world.candidate(entity) else {
                continue;
            };
            let riding = candidate.ground == Some(part.mover);
            if !riding {
                // Outside the destination bounds: not tested.
                if (0..3).any(|i| {
                    candidate.absmin[i] >= bounds.dest_maxs[i]
                        || candidate.absmax[i] <= bounds.dest_mins[i]
                }) {
                    continue;
                }
                // Inside the bounds but not stuck where it stands.
                if world.test_position(entity).is_none() {
                    continue;
                }
            }
            // G_TryPushingEntity.
            let obstacle = if part.stop_on_contact && !riding {
                // EF_MOVER_STOP: stop on contact, unsaved and unmoved.
                Some(entity)
            } else {
                let saved = world.save(entity);
                scratch.pushed.push((entity, saved));
                let delta = crate::mover_rider_delta(
                    dest_origin,
                    part.translation,
                    part.rotation,
                    candidate.origin,
                );
                world.displace(entity, &delta, riding);
                if world.test_position(entity).is_none() {
                    world.commit(entity);
                    None
                } else {
                    // Sliding trapdoors: back where it was, if that
                    // spot is clear it stays and leaves the list.
                    world.restore_position(entity, saved);
                    if world.test_position(entity).is_none() {
                        world.clear_ground(entity);
                        scratch.pushed.pop();
                        None
                    } else {
                        Some(entity)
                    }
                }
            };
            if let Some(obstacle) = obstacle {
                // Sine movers crush and never stop; the game's
                // blocked() decides, as G_MoverPush's TR_SINE check
                // and G_MoverTeam's blocked call together.
                if world.blocked(part.mover, obstacle) == BlockResponse::Ignore {
                    continue;
                }
                blocked_by = Some(obstacle);
                break;
            }
        }
        if let Some(obstacle) = blocked_by {
            // Backwards, so an entity pushed twice ends where it
            // began; then every placed part back, also in reverse.
            while let Some((entity, saved)) = scratch.pushed.pop() {
                world.restore(entity, saved);
            }
            while let Some((mover, origin, angles)) = scratch.placed.pop() {
                world.place_mover(mover, origin, angles);
            }
            scratch.listed.clear();
            return Err(PushBlocked {
                mover: part.mover,
                obstacle,
            });
        }
    }
    scratch.listed.clear();
    scratch.pushed.clear();
    scratch.placed.clear();
    Ok(())
}

/// A blocked part's trajectory held in place for one frame: the same
/// trajectory starting `frame_ms` later (stock `trTime += level.time -
/// level.previousTime` on both channels, wrapping), so the part resumes
/// from where it stopped. The game stores the result on the channel.
/// Restoring placed parts plus this hold agrees with stock
/// re-evaluating every part, except on a frame where a trajectory was
/// replaced mid-frame, where stock overwrites the position anyway.
pub fn hold_trajectory(trajectory: Trajectory, frame_ms: i32) -> Trajectory {
    Trajectory {
        time_ms: trajectory.time_ms.wrapping_add(frame_ms),
        ..trajectory
    }
}
