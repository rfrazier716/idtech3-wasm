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
//!    sine movers crush and never stop; the damage is the game's),
//!    [`BlockResponse::Stop`] fails the team.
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
        let _ = (mover, pos, apos, now_ms, origin, angles, bounds, abs_bounds);
        todo!("fill: sync position_at for both channels, subtract")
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
    let _ = part;
    todo!("fill: both G_MoverPush branches, f32, RadiusFromBounds with the leaf length")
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
    /// what happens to the team.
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
    let _ = (
        parts,
        world,
        &mut scratch.listed,
        &mut scratch.pushed,
        &mut scratch.placed,
    );
    todo!("fill: G_MoverTeam / G_MoverPush / G_TryPushingEntity order with reverse rollback")
}

/// A blocked part's trajectory held in place for one frame: the same
/// trajectory starting `frame_ms` later (stock `trTime += level.time -
/// level.previousTime` on both channels, wrapping), so the part resumes
/// from where it stopped. The game stores the result on the channel.
pub fn hold_trajectory(trajectory: Trajectory, frame_ms: i32) -> Trajectory {
    let _ = (trajectory, frame_ms);
    todo!("fill: time_ms wrapping_add frame_ms")
}
