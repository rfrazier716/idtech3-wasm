//! Shared fixtures for the world-entities tests.
//!
//! `STOCK_LUMP` is a hand-written entity lump in the shape q3map2
//! writes (one key/value pair per line, quoted, no comments), covering
//! every mover the crate models plus a jump pad and its apex. The fill
//! adds `BoxWorld`, the fake `PushWorld` the push and consumer tests
//! share (dense `Vec` of axis-aligned boxes indexed by `EntityNum`, a
//! box-overlap start-solid test, and a call log for order checks).
#![allow(dead_code)]

/// A stock-shaped map: worldspawn, a two-part door team, a plat, a
/// button targeting the door, a train on a three-corner loop, a
/// bobber, a pendulum, a rotator, a jump pad aimed at a
/// target_position, and a spawn point.
pub const STOCK_LUMP: &[u8] = br#"{
"classname" "worldspawn"
"message" "world-entities fixture"
"gravity" "800"
}
{
"classname" "func_door"
"model" "*1"
"angle" "90"
"speed" "200"
"wait" "2"
"lip" "8"
"team" "gate"
"targetname" "gate_doors"
"origin" "0 0 0"
}
{
"classname" "func_door"
"model" "*2"
"angle" "-90"
"speed" "200"
"wait" "2"
"lip" "8"
"team" "gate"
}
{
"classname" "func_plat"
"model" "*3"
"height" "128"
"speed" "150"
}
{
"classname" "func_button"
"model" "*4"
"angle" "-2"
"target" "gate_doors"
"wait" "1"
}
{
"classname" "func_train"
"model" "*5"
"target" "corner_a"
"speed" "120"
"origin" "256 0 64"
}
{
"classname" "path_corner"
"targetname" "corner_a"
"target" "corner_b"
"origin" "256 0 64"
}
{
"classname" "path_corner"
"targetname" "corner_b"
"target" "corner_c"
"origin" "512 0 64"
"speed" "240"
}
{
"classname" "path_corner"
"targetname" "corner_c"
"target" "corner_a"
"origin" "512 256 64"
"wait" "1.5"
}
{
"classname" "func_bobbing"
"model" "*6"
"height" "24"
"speed" "3"
"phase" "0.25"
"spawnflags" "1"
}
{
"classname" "func_pendulum"
"model" "*7"
"speed" "40"
"origin" "-256 0 256"
}
{
"classname" "func_rotating"
"model" "*8"
"speed" "90"
"spawnflags" "1"
"origin" "-512 0 32"
}
{
"classname" "trigger_push"
"model" "*9"
"target" "pad_apex"
}
{
"classname" "target_position"
"targetname" "pad_apex"
"origin" "0 512 384"
}
{
"classname" "info_player_deathmatch"
"origin" "64 64 24"
"angle" "45"
}
"#;

/// The 64-bit LCG every seeded test uses (Knuth's MMIX constants).
pub fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

/// FNV-1a 64, for digests.
pub fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x100000001b3);
    }
}

/// FNV-1a 64 offset basis.
pub const FNV_START: u64 = 0xcbf29ce484222325;

use contracts::{EntityNum, Vec3};
use world_entities::{BlockResponse, Candidate, PushWorld, RiderDelta};

/// One box in [`BoxWorld`]: axis-aligned, `origin + mins..origin +
/// maxs` is its absolute bounds whatever its angles (the fake trace is
/// a box-overlap test, as the push test header describes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxEnt {
    pub origin: Vec3,
    pub angles: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub ground: Option<EntityNum>,
    /// `candidate()` answers `Some` only for pushable boxes (stock
    /// pushes items, players and physics objects).
    pub pushable: bool,
    /// Solid boxes block `test_position`; mover parts and pushable
    /// boxes are solid, triggers and corners are not.
    pub solid: bool,
    /// A client's yaw delta angle, in short units: displacing turns
    /// it, `restore_position` keeps the turn, `restore` undoes it.
    pub view_yaw: i32,
}

impl BoxEnt {
    pub fn new(origin: Vec3, mins: Vec3, maxs: Vec3) -> Self {
        BoxEnt {
            origin,
            angles: [0.0; 3],
            mins,
            maxs,
            ground: None,
            pushable: false,
            solid: true,
            view_yaw: 0,
        }
    }
    pub fn absmin(&self) -> Vec3 {
        [
            self.origin[0] + self.mins[0],
            self.origin[1] + self.mins[1],
            self.origin[2] + self.mins[2],
        ]
    }
    pub fn absmax(&self) -> Vec3 {
        [
            self.origin[0] + self.maxs[0],
            self.origin[1] + self.maxs[1],
            self.origin[2] + self.maxs[2],
        ]
    }
}

/// One logged world call, for order comparisons between the crate and
/// the C oracles (both drive the same trait surface).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    EntitiesInBox(EntityNum),
    PlaceMover(EntityNum),
    Displace(EntityNum, bool),
    TestPosition(EntityNum),
    RestorePosition(EntityNum),
    Restore(EntityNum),
    ClearGround(EntityNum),
    Commit(EntityNum),
    Blocked(EntityNum, EntityNum),
}

/// The fake `PushWorld`: dense boxes indexed by entity number, a
/// strict-overlap start-solid test (touching faces are clear, as a
/// trace against a brush is), and a call log.
#[derive(Clone, Debug)]
pub struct BoxWorld {
    pub ents: Vec<Option<BoxEnt>>,
    pub log: Vec<Call>,
    /// What `blocked()` answers; the game's policy in one field.
    pub block_response: BlockResponse,
}

impl BoxWorld {
    pub fn new(capacity: usize) -> Self {
        BoxWorld {
            ents: vec![None; capacity],
            log: Vec::new(),
            block_response: BlockResponse::Stop,
        }
    }
    pub fn add(&mut self, num: u32, ent: BoxEnt) -> EntityNum {
        let num = EntityNum::new(num as i32, self.ents.len() as u32).unwrap();
        self.ents[num.index()] = Some(ent);
        num
    }
    pub fn ent(&self, num: EntityNum) -> &BoxEnt {
        self.ents[num.index()].as_ref().unwrap()
    }
    pub fn ent_mut(&mut self, num: EntityNum) -> &mut BoxEnt {
        self.ents[num.index()].as_mut().unwrap()
    }
    fn overlaps(a_min: Vec3, a_max: Vec3, b_min: Vec3, b_max: Vec3) -> bool {
        (0..3).all(|i| a_min[i] < b_max[i] && a_max[i] > b_min[i])
    }
}

impl PushWorld for BoxWorld {
    type Saved = (Vec3, Vec3, i32);

    fn entities_in_box(
        &mut self,
        mins: Vec3,
        maxs: Vec3,
        exclude: EntityNum,
        out: &mut Vec<EntityNum>,
    ) {
        self.log.push(Call::EntitiesInBox(exclude));
        for (index, slot) in self.ents.iter().enumerate() {
            let Some(ent) = slot else { continue };
            let num = EntityNum::new(index as i32, self.ents.len() as u32).unwrap();
            if num == exclude {
                continue;
            }
            // trap_EntitiesInBox: bounds touching the box are listed.
            if (0..3).all(|i| ent.absmin()[i] <= maxs[i] && ent.absmax()[i] >= mins[i]) {
                out.push(num);
            }
        }
    }

    fn place_mover(&mut self, mover: EntityNum, origin: Vec3, angles: Vec3) {
        self.log.push(Call::PlaceMover(mover));
        let ent = self.ent_mut(mover);
        ent.origin = origin;
        ent.angles = angles;
    }

    fn candidate(&self, entity: EntityNum) -> Option<Candidate> {
        let ent = self.ents[entity.index()].as_ref()?;
        if !ent.pushable {
            return None;
        }
        Some(Candidate {
            origin: ent.origin,
            absmin: ent.absmin(),
            absmax: ent.absmax(),
            ground: ent.ground,
        })
    }

    fn save(&self, entity: EntityNum) -> Self::Saved {
        let ent = self.ent(entity);
        (ent.origin, ent.angles, ent.view_yaw)
    }

    fn displace(&mut self, entity: EntityNum, delta: &RiderDelta, riding: bool) {
        self.log.push(Call::Displace(entity, riding));
        let ent = self.ent_mut(entity);
        ent.origin = delta.apply_sequential(ent.origin);
        ent.view_yaw += deterministic_math::angle_to_short(delta.yaw_deg);
        if !riding {
            ent.ground = None;
        }
    }

    fn test_position(&mut self, entity: EntityNum) -> Option<EntityNum> {
        self.log.push(Call::TestPosition(entity));
        let me = *self.ent(entity);
        for (index, slot) in self.ents.iter().enumerate() {
            let Some(other) = slot else { continue };
            if index == entity.index() || !other.solid {
                continue;
            }
            if Self::overlaps(me.absmin(), me.absmax(), other.absmin(), other.absmax()) {
                return Some(EntityNum::new(index as i32, self.ents.len() as u32).unwrap());
            }
        }
        None
    }

    fn restore_position(&mut self, entity: EntityNum, saved: Self::Saved) {
        self.log.push(Call::RestorePosition(entity));
        let ent = self.ent_mut(entity);
        ent.origin = saved.0;
        ent.angles = saved.1;
        // The view turn is kept, as stock keeps delta_angles here.
    }

    fn restore(&mut self, entity: EntityNum, saved: Self::Saved) {
        self.log.push(Call::Restore(entity));
        let ent = self.ent_mut(entity);
        ent.origin = saved.0;
        ent.angles = saved.1;
        ent.view_yaw = saved.2;
    }

    fn clear_ground(&mut self, entity: EntityNum) {
        self.log.push(Call::ClearGround(entity));
        self.ent_mut(entity).ground = None;
    }

    fn commit(&mut self, entity: EntityNum) {
        self.log.push(Call::Commit(entity));
    }

    fn blocked(&mut self, mover: EntityNum, obstacle: EntityNum) -> BlockResponse {
        self.log.push(Call::Blocked(mover, obstacle));
        self.block_response
    }
}
