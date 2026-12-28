//! Movement AI (M3): the `BotTravel_*` executors and move state.
//!
//! Ported from `engine/code/botlib/be_ai_move.c` / `be_ai_move.h`:
//! the per-bot [`MoveState`], the travel executors that turn one
//! reachability into elementary actions, and the `BotMoveToGoal`
//! dispatch that picks/keeps a reachability and runs the matching
//! executor (or its `BotFinishTravel_*` counterpart while airborne).
//!
//! The deterministic halves come from M2: prediction, gap/barrier
//! checks, air control and direction helpers from
//! [`crate::movement`], reachability/area data from [`crate::aas`],
//! travel flags and routing from [`crate::route`], and the
//! elementary-action accumulator from [`crate::ea`]. What M2 does
//! not own — the BSP/entity collision world (`AAS_Trace` with an
//! entity result, mover origins, grapple missile entities, brush
//! model epairs) — is the [`MoveWorld`] trait, mirroring
//! [`MovementWorld`]. Its default methods describe an empty entity
//! world (no entities, no movers), so a plain AAS world still works;
//! an integration with real entities overrides them.
//!
//! C globals become explicit state: `botmovestates[]` is the
//! caller-owned [`MoveState`] (or [`MoveStatePool`] for handle
//! parity), `modeltypes[]` lives in [`MoveAi`], the `sv_*` and
//! weapon/grapple libvars are [`MoveLibVars`], `AAS_Time()` is
//! [`MoveAi::now`] (set it every think), and `crandom()` draws from
//! the `random` closure in [`MoveAi`] (`random()` in `[0, 1)`, as in
//! `crate::weight`; `crandom() = 2.0 * (random() - 0.5)`,
//! q_shared.h:678). `EA_Command` strings (grapple on/off) accumulate
//! in [`MoveAi::commands`] for the caller to send and drain.
//!
//! Quirks are preserved and flagged `QUIRK:` where they occur, as in
//! [`crate::movement`]. Debug prints and debug lines are dropped.

use alloc::string::String;
use alloc::vec::Vec;

use crate::Vec3;
use crate::aas::{
    AREACONTENTS_JUMPPAD, Aas, PRESENCE_CROUCH, PRESENCE_NORMAL, Reachability, TRAVEL_BARRIERJUMP,
    TRAVEL_BFGJUMP, TRAVEL_CROUCH, TRAVEL_ELEVATOR, TRAVEL_FUNCBOB, TRAVEL_GRAPPLEHOOK,
    TRAVEL_JUMP, TRAVEL_JUMPPAD, TRAVEL_LADDER, TRAVEL_ROCKETJUMP, TRAVEL_SWIM, TRAVEL_TELEPORT,
    TRAVEL_WALK, TRAVEL_WALKOFFLEDGE, TRAVEL_WATERJUMP, TRAVELTYPE_MASK,
};
use crate::ea::{ClientCommand, ElementaryActions};
use crate::movement::{
    AiMoveLibVars, CONTENTS_LAVA, CONTENTS_SLIME, CONTENTS_SOLID, CONTENTS_WATER, MovementWorld,
    PREDICTIONTIME_JUMP, PhysSettings, PredictParams, SE_ENTERLAVA, SE_ENTERSLIME, SE_ENTERWATER,
    SE_HITGROUND, SE_HITGROUNDDAMAGE, against_ladder, air_control, check_barrier_jump,
    gap_distance, horizontal_velocity_for_jump, jump_reach_run_start, jumppad_travel_direction,
    ladder_travel_directions, on_ground, predict_client_movement, presence_type_bounding_box,
    swim_direction, swimming,
};
use crate::route::{
    Router, TFL_DONOTENTER, TFL_JUMPPAD, area_contents_travel_flags, area_do_not_enter,
    next_area_reachability, next_model_reachability, reachability_from_num, travel_flag_for_type,
};

// ---------------------------------------------------------------------------
// Constants (be_ai_move.h, be_ai_move.c:88-111, q_shared.h, surfaceflags.h)
// ---------------------------------------------------------------------------

// Movement types for `BotMoveInDirection` (be_ai_move.h:38-43).
pub const MOVE_WALK: i32 = 1;
pub const MOVE_CROUCH: i32 = 2;
pub const MOVE_JUMP: i32 = 4;
pub const MOVE_GRAPPLE: i32 = 8;
pub const MOVE_ROCKETJUMP: i32 = 16;
pub const MOVE_BFGJUMP: i32 = 32;

// Move flags (be_ai_move.h:45-54). `MFL_ONGROUND`, `MFL_TELEPORTED`,
// `MFL_WATERJUMP` and `MFL_GRAPPLEPULL` are set outside the movement
// code, from the player state (be_ai_move.c:49-51).
pub const MFL_BARRIERJUMP: i32 = 1;
pub const MFL_ONGROUND: i32 = 2;
pub const MFL_SWIMMING: i32 = 4;
pub const MFL_AGAINSTLADDER: i32 = 8;
pub const MFL_WATERJUMP: i32 = 16;
pub const MFL_TELEPORTED: i32 = 32;
pub const MFL_GRAPPLEPULL: i32 = 64;
pub const MFL_ACTIVEGRAPPLE: i32 = 128;
pub const MFL_GRAPPLERESET: i32 = 256;
pub const MFL_WALK: i32 = 512;

// Move result flags (be_ai_move.h:56-64).
pub const MOVERESULT_MOVEMENTVIEW: i32 = 1;
pub const MOVERESULT_SWIMVIEW: i32 = 2;
pub const MOVERESULT_WAITING: i32 = 4;
pub const MOVERESULT_MOVEMENTVIEWSET: i32 = 8;
pub const MOVERESULT_MOVEMENTWEAPON: i32 = 16;
pub const MOVERESULT_ONTOPOFOBSTACLE: i32 = 32;
pub const MOVERESULT_ONTOPOF_FUNCBOB: i32 = 64;
pub const MOVERESULT_ONTOPOF_ELEVATOR: i32 = 128;
pub const MOVERESULT_BLOCKEDBYAVOIDSPOT: i32 = 256;

/// Reachabilities remembered for avoidance (be_ai_move.h:66).
pub const MAX_AVOIDREACH: usize = 1;
/// Avoid spots remembered (be_ai_move.h:67).
pub const MAX_AVOIDSPOTS: usize = 32;

// Avoid spot types (be_ai_move.h:69-71).
pub const AVOID_CLEAR: i32 = 0;
pub const AVOID_ALWAYS: i32 = 1;
pub const AVOID_DONTBLOCK: i32 = 2;

// Result types (be_ai_move.h:73-76).
pub const RESULTTYPE_ELEVATORUP: i32 = 1;
pub const RESULTTYPE_WAITFORFUNCBOBBING: i32 = 2;
pub const RESULTTYPE_BADGRAPPLEPATH: i32 = 4;
pub const RESULTTYPE_INSOLIDAREA: i32 = 8;

/// Seconds a used reachability is avoided (be_ai_move.c:90).
pub const AVOIDREACH_TIME: f32 = 6.0;
/// Tries before avoidance actually blocks (be_ai_move.c:91).
pub const AVOIDREACH_TRIES: i32 = 4;

// Brush model types (be_ai_move.c:97-100).
pub const MODELTYPE_FUNC_PLAT: i32 = 1;
pub const MODELTYPE_FUNC_BOB: i32 = 2;
pub const MODELTYPE_FUNC_DOOR: i32 = 3;
pub const MODELTYPE_FUNC_STATIC: i32 = 4;

/// `MAX_MODELS` (q_shared.h:1096): size of the model-type table.
pub const MAX_MODELS: usize = 256;
/// `MAX_CLIENTS` (q_shared.h:1082): move-state pool size.
pub const MAX_CLIENTS: usize = 64;
/// `ENTITYNUM_NONE` (q_shared.h:1091): trace hit nothing.
pub const ENTITYNUM_NONE: i32 = 1023;
/// `ENTITYNUM_WORLD` (q_shared.h:1092): trace hit the world.
pub const ENTITYNUM_WORLD: i32 = 1022;

/// `CONTENTS_PLAYERCLIP` (surfaceflags.h:42).
pub const CONTENTS_PLAYERCLIP: i32 = 0x1_0000;
/// `CONTENTS_BODY` (surfaceflags.h:54).
pub const CONTENTS_BODY: i32 = 0x200_0000;

// ---------------------------------------------------------------------------
// Libvars (be_ai_move.c:102-111,3525-3544 BotSetupMoveAI)
// ---------------------------------------------------------------------------

/// The libvars `be_ai_move.c` reads, with `BotSetupMoveAI` defaults
/// (be_ai_move.c:3528-3542). Values stay `f32` because C reads some
/// as floats (`offhandgrapple->value` truthiness) and truncates
/// others (`(int) weapindex_rocketlauncher->value`); the casts below
/// reproduce that. The `sv_*` trio is [`AiMoveLibVars`] from M2.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveLibVars {
    /// `sv_step` / `sv_maxbarrier` / `sv_gravity`.
    pub sv: AiMoveLibVars,
    /// `weapindex_rocketlauncher`, default `"5"`.
    pub weapindex_rocketlauncher: f32,
    /// `weapindex_bfg10k`, default `"9"`.
    pub weapindex_bfg10k: f32,
    /// `weapindex_grapple`, default `"10"`.
    pub weapindex_grapple: f32,
    /// `entitytypemissile`, default `"3"`.
    pub entitytypemissile: f32,
    /// `offhandgrapple`, default `"0"`.
    pub offhandgrapple: f32,
    /// `cmd_grappleon`, default `"grappleon"`.
    pub cmd_grappleon: String,
    /// `cmd_grappleoff`, default `"grappleoff"`.
    pub cmd_grappleoff: String,
}

impl Default for MoveLibVars {
    fn default() -> Self {
        Self {
            sv: AiMoveLibVars::DEFAULT,
            weapindex_rocketlauncher: 5.0,
            weapindex_bfg10k: 9.0,
            weapindex_grapple: 10.0,
            entitytypemissile: 3.0,
            offhandgrapple: 0.0,
            cmd_grappleon: String::from("grappleon"),
            cmd_grappleoff: String::from("grappleoff"),
        }
    }
}

// ---------------------------------------------------------------------------
// Move state (be_ai_move.c:52-86, be_ai_move.h:84-117)
// ---------------------------------------------------------------------------

/// `bot_avoidspot_t` (be_ai_move.h:112-117).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AvoidSpot {
    pub origin: Vec3,
    pub radius: f32,
    /// `AVOID_*`.
    pub spot_type: i32,
}

/// `bot_initmove_t` (be_ai_move.h:84-96): per-think inputs copied
/// into the move state by [`MoveState::init`]. `or_moveflags` carries
/// the player-state flags (`MFL_ONGROUND`, `MFL_TELEPORTED`,
/// `MFL_WATERJUMP`, `MFL_WALK`, `MFL_GRAPPLEPULL`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InitMove {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub viewoffset: Vec3,
    pub entitynum: i32,
    pub client: i32,
    pub thinktime: f32,
    pub presencetype: i32,
    pub viewangles: Vec3,
    pub or_moveflags: i32,
}

/// `bot_movestate_t` (be_ai_move.c:52-86). The caller owns one per
/// bot; a fresh one is all-zero, matching C's cleared allocation
/// (be_ai_move.c:132).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveState {
    // Input vars, set outside the movement code (via `init`).
    pub origin: Vec3,
    pub velocity: Vec3,
    pub viewoffset: Vec3,
    pub entitynum: i32,
    pub client: i32,
    pub thinktime: f32,
    pub presencetype: i32,
    pub viewangles: Vec3,
    // State vars.
    pub areanum: i32,
    pub lastareanum: i32,
    pub lastgoalareanum: i32,
    pub lastreachnum: i32,
    pub lastorigin: Vec3,
    /// Area the current reachability starts in.
    pub reachareanum: i32,
    /// `MFL_*` bitmask.
    pub moveflags: i32,
    /// Reachability number the bot jumped for, 0 if not jumped.
    pub jumpreach: i32,
    pub grapplevisible_time: f32,
    pub lastgrappledist: f32,
    /// `AAS_Time()` deadline for the current reachability.
    pub reachability_time: f32,
    pub avoidreach: [i32; MAX_AVOIDREACH],
    pub avoidreachtimes: [f32; MAX_AVOIDREACH],
    pub avoidreachtries: [i32; MAX_AVOIDREACH],
    pub avoidspots: [AvoidSpot; MAX_AVOIDSPOTS],
    pub numavoidspots: usize,
}

impl Default for MoveState {
    fn default() -> Self {
        Self {
            origin: [0.0; 3],
            velocity: [0.0; 3],
            viewoffset: [0.0; 3],
            entitynum: 0,
            client: 0,
            thinktime: 0.0,
            presencetype: 0,
            viewangles: [0.0; 3],
            areanum: 0,
            lastareanum: 0,
            lastgoalareanum: 0,
            lastreachnum: 0,
            lastorigin: [0.0; 3],
            reachareanum: 0,
            moveflags: 0,
            jumpreach: 0,
            grapplevisible_time: 0.0,
            lastgrappledist: 0.0,
            reachability_time: 0.0,
            avoidreach: [0; MAX_AVOIDREACH],
            avoidreachtimes: [0.0; MAX_AVOIDREACH],
            avoidreachtries: [0; MAX_AVOIDREACH],
            avoidspots: [AvoidSpot::default(); MAX_AVOIDSPOTS],
            numavoidspots: 0,
        }
    }
}

impl MoveState {
    pub fn new() -> Self {
        Self::default()
    }

    /// `BotInitMoveState` (be_ai_move.c:186-210): copy the inputs
    /// and sync the five player-state move flags; every other flag
    /// (barrier jump, grapple, ...) persists across thinks.
    pub fn init(&mut self, initmove: &InitMove) {
        self.origin = initmove.origin;
        self.velocity = initmove.velocity;
        self.viewoffset = initmove.viewoffset;
        self.entitynum = initmove.entitynum;
        self.client = initmove.client;
        self.thinktime = initmove.thinktime;
        self.presencetype = initmove.presencetype;
        self.viewangles = initmove.viewangles;
        for flag in [
            MFL_ONGROUND,
            MFL_TELEPORTED,
            MFL_WATERJUMP,
            MFL_WALK,
            MFL_GRAPPLEPULL,
        ] {
            self.moveflags &= !flag;
            if initmove.or_moveflags & flag != 0 {
                self.moveflags |= flag;
            }
        }
    }

    /// `BotResetMoveState` (be_ai_move.c:3511-3520): zero everything.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `BotResetAvoidReach` (be_ai_move.c:3465-3476).
    pub fn reset_avoid_reach(&mut self) {
        self.avoidreach = [0; MAX_AVOIDREACH];
        self.avoidreachtimes = [0.0; MAX_AVOIDREACH];
        self.avoidreachtries = [0; MAX_AVOIDREACH];
    }

    /// `BotResetLastAvoidReach` (be_ai_move.c:3481-3506): forgive
    /// the most recently avoided reachability (latest deadline,
    /// first such slot on ties).
    pub fn reset_last_avoid_reach(&mut self) {
        let mut latesttime = 0.0f32;
        let mut latest = 0usize;
        for (i, &time) in self.avoidreachtimes.iter().enumerate() {
            if time > latesttime {
                latesttime = time;
                latest = i;
            }
        }
        if latesttime != 0.0 {
            self.avoidreachtimes[latest] = 0.0;
            if self.avoidreachtries[latest] > 0 {
                self.avoidreachtries[latest] -= 1;
            }
        }
    }

    /// `BotAddAvoidSpot` (be_ai_move.c:717-737). `AVOID_CLEAR`
    /// empties the list; spots past [`MAX_AVOIDSPOTS`] are dropped.
    pub fn add_avoid_spot(&mut self, origin: Vec3, radius: f32, spot_type: i32) {
        if spot_type == AVOID_CLEAR {
            self.numavoidspots = 0;
            return;
        }
        if self.numavoidspots >= MAX_AVOIDSPOTS {
            return;
        }
        self.avoidspots[self.numavoidspots] = AvoidSpot {
            origin,
            radius,
            spot_type,
        };
        self.numavoidspots += 1;
    }
}

/// Handle pool with `BotAllocMoveState` / `BotFreeMoveState`
/// semantics (be_ai_move.c:125-160) for callers that keep C's
/// 1..=[`MAX_CLIENTS`] handles. Owning a [`MoveState`] directly is
/// the usual Rust shape; this exists for parity.
#[derive(Clone, Debug, Default)]
pub struct MoveStatePool {
    states: Vec<Option<MoveState>>,
}

impl MoveStatePool {
    pub fn new() -> Self {
        Self {
            states: (0..=MAX_CLIENTS).map(|_| None).collect(),
        }
    }

    /// Lowest free handle in `1..=MAX_CLIENTS`, 0 when full.
    pub fn alloc(&mut self) -> i32 {
        for (handle, state) in self.states.iter_mut().enumerate().skip(1) {
            if state.is_none() {
                *state = Some(MoveState::default());
                return handle as i32;
            }
        }
        0
    }

    /// Free a handle; false for out-of-range or unallocated handles
    /// (C prints `PRT_FATAL` and returns, be_ai_move.c:149-157).
    pub fn free(&mut self, handle: i32) -> bool {
        if !(1..=MAX_CLIENTS as i32).contains(&handle) {
            return false;
        }
        self.states[handle as usize].take().is_some()
    }

    pub fn get(&self, handle: i32) -> Option<&MoveState> {
        if !(1..=MAX_CLIENTS as i32).contains(&handle) {
            return None;
        }
        self.states[handle as usize].as_ref()
    }

    pub fn get_mut(&mut self, handle: i32) -> Option<&mut MoveState> {
        if !(1..=MAX_CLIENTS as i32).contains(&handle) {
            return None;
        }
        self.states[handle as usize].as_mut()
    }
}

/// `bot_moveresult_t` (be_ai_move.h:100-110). `ideal_viewangles` is
/// only valid when `MOVERESULT_MOVEMENTVIEW`/`SWIMVIEW` is set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveResult {
    pub failure: bool,
    /// `RESULTTYPE_*` failure/blocked type (C field `type`).
    pub result_type: i32,
    pub blocked: bool,
    pub blockentity: i32,
    /// Last executed travel type (full traveltype word).
    pub traveltype: i32,
    /// `MOVERESULT_*` bitmask.
    pub flags: i32,
    /// Weapon used for movement.
    pub weapon: i32,
    pub movedir: Vec3,
    pub ideal_viewangles: Vec3,
}

/// The `bot_goal_t` fields movement reads (be_ai_goal.h:41-50):
/// origin, area, and entity (visibility tests). The goal layer
/// adapts its goal type to this.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveGoal {
    pub origin: Vec3,
    pub areanum: i32,
    pub entitynum: i32,
}

// ---------------------------------------------------------------------------
// Entity/BSP world queries (the AAS entity layer, as a trait)
// ---------------------------------------------------------------------------

/// The fields of `bsp_trace_t` (botlib.h:120-137) movement reads:
/// like [`BspTrace`] plus the entity hit and `allsolid`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntTrace {
    pub startsolid: bool,
    pub allsolid: bool,
    pub fraction: f32,
    pub endpos: Vec3,
    /// Entity hit, [`ENTITYNUM_WORLD`] or [`ENTITYNUM_NONE`].
    pub ent: i32,
}

impl Default for EntTrace {
    fn default() -> Self {
        Self {
            startsolid: false,
            allsolid: false,
            fraction: 1.0,
            endpos: [0.0; 3],
            ent: ENTITYNUM_NONE,
        }
    }
}

/// BSP/entity queries `be_ai_move.c` makes beyond [`MovementWorld`].
/// Every method defaults to an empty entity world: no entities, no
/// movers, and BSP traces that can only hit the world (delegating to
/// [`MovementWorld::trace_bsp`]). An integration with live entities
/// overrides the ones it can answer.
pub trait MoveWorld: MovementWorld {
    /// `AAS_Trace(start, mins, maxs, end, passent, contents)` with
    /// the entity result kept. `None` mins/maxs is C's `NULL`.
    fn trace_bsp_ent(
        &self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        passent: i32,
        contents: i32,
    ) -> EntTrace {
        let trace = self.trace_bsp(start, mins, maxs, end, passent, contents);
        EntTrace {
            startsolid: trace.startsolid,
            allsolid: trace.startsolid,
            fraction: trace.fraction,
            endpos: trace.endpos,
            ent: if trace.fraction < 1.0 {
                ENTITYNUM_WORLD
            } else {
                ENTITYNUM_NONE
            },
        }
    }

    /// `AAS_EntityModelindex(entnum)`: brush model index, 0 if none.
    fn entity_modelindex(&self, _entnum: i32) -> i32 {
        0
    }

    /// `AAS_EntityModelNum(entnum)`: model number of a mover entity.
    fn entity_model_num(&self, _entnum: i32) -> i32 {
        0
    }

    /// `AAS_NextEntity(entnum)`: next entity number, 0 when done.
    fn next_entity(&self, _entnum: i32) -> i32 {
        0
    }

    /// `AAS_EntityType(entnum)`.
    fn entity_type(&self, _entnum: i32) -> i32 {
        0
    }

    /// `aas_entityinfo_t.weapon` from `AAS_EntityInfo(entnum)`, the
    /// only field grapple state reads (be_ai_move.c:2508).
    fn entity_weapon(&self, _entnum: i32) -> i32 {
        0
    }

    /// `AAS_BSPModelMinsMaxsOrigin(modelnum, angles, ...)`: returns
    /// `(mins, maxs, origin)` of the brush model at `angles`.
    fn bsp_model_mins_maxs_origin(&self, _modelnum: i32, _angles: Vec3) -> (Vec3, Vec3, Vec3) {
        ([0.0; 3], [0.0; 3], [0.0; 3])
    }

    /// `AAS_OriginOfMoverWithModelNum(modelnum, origin)`: current
    /// origin of the mover entity using this model, `None` when no
    /// such entity exists.
    fn origin_of_mover_with_model_num(&self, _modelnum: i32) -> Option<Vec3> {
        None
    }

    /// `AAS_NextBSPEntity(ent)`: next BSP entity, 0 when done.
    fn next_bsp_entity(&self, _ent: i32) -> i32 {
        0
    }

    /// `AAS_ValueForBSPEpairKey(ent, key, ...)`: the epair value, or
    /// `None` when the key is absent.
    fn bsp_epair(&self, _ent: i32, _key: &str) -> Option<String> {
        None
    }
}

// ---------------------------------------------------------------------------
// Small vector helpers (q_math.c / l_utils.h semantics)
// ---------------------------------------------------------------------------

/// Deterministic `f32` Newton `sqrt` through the shared math
/// crate, preserving the exact bot trajectory rounding.
fn sqrt(value: f32) -> f32 {
    math::sqrt_f32_newton(value)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(v: Vec3) -> f32 {
    sqrt(dot(v, v))
}

/// `VectorNormalize` (q_math.c:799-816): scales in place, returns
/// the original length; a zero vector is left untouched, length 0.
fn normalize(v: &mut Vec3) -> f32 {
    let mut len = dot(*v, *v);
    if len != 0.0 {
        let ilength = 1.0 / sqrt(len);
        len *= ilength;
        v[0] *= ilength;
        v[1] *= ilength;
        v[2] *= ilength;
    }
    len
}

/// `VectorNormalize2` (q_math.c): normalize `v` into a fresh vector,
/// returning it (zero stays zero).
fn normalize2(v: Vec3) -> Vec3 {
    let mut out = v;
    normalize(&mut out);
    out
}

/// `atan2` in radians through the shared deterministic math crate,
/// preserving exact `f32` bot aim/angle rounding.
fn atan2(y: f32, x: f32) -> f32 {
    math::atan2_f32(y, x)
}

/// `Vector2Angles` / `vectoangles` (q_math.c:376-413): direction to
/// `[pitch, yaw, roll]` degrees, yaw in `[0, 360)`, pitch negated
/// (looking up is negative). A purely vertical direction gives yaw 0
/// and pitch -90 (up) or -270 (down, and for the zero vector).
pub fn vector2angles(v: Vec3) -> Vec3 {
    let (yaw, pitch);
    if v[1] == 0.0 && v[0] == 0.0 {
        yaw = 0.0;
        pitch = if v[2] > 0.0 { 90.0 } else { 270.0 };
    } else {
        let mut y = if v[0] != 0.0 {
            atan2(v[1], v[0]) * 180.0 / core::f32::consts::PI
        } else if v[1] > 0.0 {
            90.0
        } else {
            270.0
        };
        if y < 0.0 {
            y += 360.0;
        }
        yaw = y;
        let forward = sqrt(v[0] * v[0] + v[1] * v[1]);
        let mut p = atan2(v[2], forward) * 180.0 / core::f32::consts::PI;
        if p < 0.0 {
            p += 360.0;
        }
        pitch = p;
    }
    [-pitch, yaw, 0.0]
}

/// `AngleDiff` (be_ai_move.c:218-231). QUIRK: only one 360 wrap is
/// applied, so inputs more than a turn apart stay out of range.
pub fn angle_diff(ang1: f32, ang2: f32) -> f32 {
    let mut diff = ang1 - ang2;
    if ang1 > ang2 {
        if diff > 180.0 {
            diff -= 360.0;
        }
    } else if diff < -180.0 {
        diff += 360.0;
    }
    diff
}

/// `Intersection` (be_ai_move.c:1250-1271): 2D segment intersection.
/// QUIRK: the result is truncated through `(int)` casts. Nothing in
/// `be_ai_move.c` calls it; kept for parity.
pub fn intersection(p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], p4: [f32; 2]) -> Option<[f32; 2]> {
    let dx1 = p2[0] - p1[0];
    let dy1 = p2[1] - p1[1];
    let dx2 = p4[0] - p3[0];
    let dy2 = p4[1] - p3[1];
    let d = dy1 * dx2 - dx1 * dy2;
    if d != 0.0 {
        let x1 = p1[1] * dx1 - p1[0] * dy1;
        let x2 = p3[1] * dx2 - p3[0] * dy2;
        Some([
            ((dx1 * x2 - dx2 * x1) / d) as i32 as f32,
            ((dy1 * x2 - dy2 * x1) / d) as i32 as f32,
        ])
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// MoveAi context
// ---------------------------------------------------------------------------

/// The movement-AI context: everything C reached through globals.
/// One per map (the router and model-type table are map state);
/// [`MoveState`] and [`ElementaryActions`] stay per bot.
pub struct MoveAi<'a, 'r, 'w, W: MoveWorld, R: FnMut() -> f32> {
    pub world: &'w W,
    pub aas: &'a Aas,
    pub router: &'r mut Router<'a>,
    /// `phys_*` settings for prediction (M2).
    pub phys: PhysSettings,
    pub libvars: MoveLibVars,
    /// `AAS_Time()`: set before each think.
    pub now: f32,
    /// `random()` source in `[0, 1)`; `crandom()` derives from it.
    pub random: R,
    /// `EA_Command` strings emitted since the caller last drained
    /// this (grapple on/off).
    pub commands: Vec<ClientCommand>,
    /// `modeltypes[MAX_MODELS]` (be_ai_move.c:110), filled by
    /// [`MoveAi::set_brush_model_types`].
    pub modeltypes: [i32; MAX_MODELS],
}

impl<'a, 'r, 'w, W: MoveWorld, R: FnMut() -> f32> MoveAi<'a, 'r, 'w, W, R> {
    pub fn new(world: &'w W, aas: &'a Aas, router: &'r mut Router<'a>, random: R) -> Self {
        Self {
            world,
            aas,
            router,
            phys: PhysSettings::DEFAULT,
            libvars: MoveLibVars::default(),
            now: 0.0,
            random,
            commands: Vec::new(),
            modeltypes: [0; MAX_MODELS],
        }
    }

    /// `BotSetupMoveAI` (be_ai_move.c:3525-3544): libvar defaults
    /// are already in [`MoveLibVars::default`]; this fills the
    /// brush model types. Call once per map.
    pub fn setup(&mut self) {
        self.set_brush_model_types();
    }

    fn crandom(&mut self) -> f32 {
        2.0 * ((self.random)() - 0.5)
    }

    /// `AAS_AreaReachability(areanum)` (be_aas_reach.c:522-530):
    /// number of reachabilities leaving the area, 0 out of range.
    fn area_reachability(&self, areanum: i32) -> i32 {
        self.aas
            .settings(areanum)
            .map_or(0, |settings| settings.numreachableareas)
    }

    /// `BotSetBrushModelTypes` (be_ai_move.c:511-540): classify
    /// brush models by their entity classname.
    pub fn set_brush_model_types(&mut self) {
        self.modeltypes = [0; MAX_MODELS];
        let mut ent = self.world.next_bsp_entity(0);
        // C trusts the iteration to terminate; the cap only bites a
        // world that cycles forever.
        for _ in 0..100_000 {
            if ent == 0 {
                break;
            }
            if let (Some(classname), Some(model)) = (
                self.world.bsp_epair(ent, "classname"),
                self.world.bsp_epair(ent, "model"),
            ) {
                // `model[0] ? atoi(model+1) : 0` (be_ai_move.c:525).
                let modelnum = if model.is_empty() {
                    0
                } else {
                    atoi_c(model.get(1..).unwrap_or(""))
                };
                if (0..MAX_MODELS as i32).contains(&modelnum) {
                    let modeltype = if classname.eq_ignore_ascii_case("func_bobbing") {
                        MODELTYPE_FUNC_BOB
                    } else if classname.eq_ignore_ascii_case("func_plat") {
                        MODELTYPE_FUNC_PLAT
                    } else if classname.eq_ignore_ascii_case("func_door") {
                        MODELTYPE_FUNC_DOOR
                    } else if classname.eq_ignore_ascii_case("func_static") {
                        MODELTYPE_FUNC_STATIC
                    } else {
                        0
                    };
                    if modeltype != 0 {
                        self.modeltypes[modelnum as usize] = modeltype;
                    }
                }
            }
            ent = self.world.next_bsp_entity(ent);
        }
    }

    fn model_type(&self, modelnum: i32) -> i32 {
        // C indexes `modeltypes[modelnum]` unchecked
        // (be_ai_move.c:326); out of range reads as unclassified.
        if (0..MAX_MODELS as i32).contains(&modelnum) {
            self.modeltypes[modelnum as usize]
        } else {
            0
        }
    }

    /// `BotFuzzyPointReachabilityArea` (be_ai_move.c:239-291): the
    /// reachability area at/near `origin` — exact area first, then a
    /// short upward trace, then the nearest reachable area found by
    /// probing a 3x3x3 grid of traces (z layers outermost, returning
    /// after the first layer with a hit), else the first area seen.
    pub fn fuzzy_point_reachability_area(&self, origin: Vec3) -> i32 {
        let mut firstareanum = 0;
        let areanum = self.world.point_area_num(origin);
        if areanum != 0 {
            firstareanum = areanum;
            if self.area_reachability(areanum) != 0 {
                return areanum;
            }
        }
        let mut end = origin;
        end[2] += 4.0;
        for (area, _point) in self.world.trace_areas(origin, end, 10) {
            if self.area_reachability(area) != 0 {
                return area;
            }
        }
        let mut bestdist = 999999.0f32;
        let mut bestareanum = 0;
        for z in [1, 0, -1] {
            for x in [1, 0, -1] {
                for y in [1, 0, -1] {
                    let end = [
                        origin[0] + x as f32 * 8.0,
                        origin[1] + y as f32 * 8.0,
                        origin[2] + z as f32 * 12.0,
                    ];
                    for (area, point) in self.world.trace_areas(origin, end, 10) {
                        if self.area_reachability(area) != 0 {
                            let dist = length(sub(point, origin));
                            if dist < bestdist {
                                bestareanum = area;
                                bestdist = dist;
                            }
                        }
                        if firstareanum == 0 {
                            firstareanum = area;
                        }
                    }
                }
            }
            if bestareanum != 0 {
                return bestareanum;
            }
        }
        firstareanum
    }

    /// `BotReachabilityArea` (be_ai_move.c:299-358): reachability
    /// area for `origin`, accounting for standing on a mover or
    /// another entity. NOTE: the ground trace passes `client` (not
    /// the entity number) as passent (be_ai_move.c:313).
    pub fn reachability_area(&self, origin: Vec3, client: i32) -> i32 {
        let (mins, maxs) = presence_type_bounding_box(PRESENCE_CROUCH);
        let mut end = origin;
        end[2] -= 3.0;
        let trace = self.world.trace_bsp_ent(
            origin,
            Some(mins),
            Some(maxs),
            end,
            client,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        if !trace.startsolid && trace.fraction < 1.0 && trace.ent != ENTITYNUM_NONE {
            if trace.ent == ENTITYNUM_WORLD {
                return self.fuzzy_point_reachability_area(origin);
            }
            let modelnum = self.world.entity_modelindex(trace.ent);
            let modeltype = self.model_type(modelnum);
            if modeltype == MODELTYPE_FUNC_PLAT || modeltype == MODELTYPE_FUNC_BOB {
                let reachnum = next_model_reachability(self.aas, 0, modelnum);
                if reachnum != 0 {
                    return reachability_from_num(self.aas, reachnum).areanum;
                }
            }
            if swimming(self.world, origin) {
                return self.fuzzy_point_reachability_area(origin);
            }
            let areanum = self.fuzzy_point_reachability_area(origin);
            if areanum != 0 && self.area_reachability(areanum) != 0 {
                return areanum;
            }
            // Standing on some other entity: trace to the ground
            // below and answer for there.
            let mut org = origin;
            let mut end = origin;
            end[2] -= 800.0;
            let trace = self.world.trace_client_bbox(org, end, PRESENCE_CROUCH, -1);
            if !trace.startsolid {
                org = trace.endpos;
            }
            return self.fuzzy_point_reachability_area(org);
        }
        self.fuzzy_point_reachability_area(origin)
    }

    /// `BotOnMover` (be_ai_move.c:440-478): is `origin` standing on
    /// the mover this reachability uses (model number in the low
    /// half of `facenum`)?
    pub fn on_mover(&self, origin: Vec3, entnum: i32, reach: &Reachability) -> bool {
        let modelnum = reach.facenum & 0x0000_ffff;
        let (mins, maxs, _origin) = self.world.bsp_model_mins_maxs_origin(modelnum, [0.0; 3]);
        let Some(modelorigin) = self.world.origin_of_mover_with_model_num(modelnum) else {
            return false;
        };
        for i in 0..2 {
            if origin[i] > modelorigin[i] + maxs[i] + 16.0 {
                return false;
            }
            if origin[i] < modelorigin[i] + mins[i] - 16.0 {
                return false;
            }
        }
        let mut org = origin;
        org[2] += 24.0;
        let mut end = origin;
        end[2] -= 48.0;
        let trace = self.world.trace_bsp_ent(
            org,
            Some([-16.0, -16.0, -8.0]),
            Some([16.0, 16.0, 8.0]),
            end,
            entnum,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        !trace.startsolid
            && !trace.allsolid
            && trace.ent != ENTITYNUM_NONE
            && self.world.entity_model_num(trace.ent) == modelnum
    }

    /// `MoverDown` (be_ai_move.c:486-503): the plat top is below the
    /// reachability start.
    pub fn mover_down(&self, reach: &Reachability) -> bool {
        let modelnum = reach.facenum & 0x0000_ffff;
        let (_mins, maxs, _origin) = self.world.bsp_model_mins_maxs_origin(modelnum, [0.0; 3]);
        let Some(origin) = self.world.origin_of_mover_with_model_num(modelnum) else {
            return false;
        };
        origin[2] + maxs[2] < reach.start[2]
    }

    /// `MoverBottomCenter` (be_ai_move.c:971-989): point just above
    /// the mover in its bottom position. QUIRK: when no mover entity
    /// exists C only prints and keeps the BSP model origin
    /// (be_ai_move.c:981-984); same here.
    pub fn mover_bottom_center(&self, reach: &Reachability) -> Vec3 {
        let modelnum = reach.facenum & 0x0000_ffff;
        let (mins, maxs, bsp_origin) = self.world.bsp_model_mins_maxs_origin(modelnum, [0.0; 3]);
        let origin = self
            .world
            .origin_of_mover_with_model_num(modelnum)
            .unwrap_or(bsp_origin);
        let mids = [mins[0] + maxs[0], mins[1] + maxs[1], mins[2] + maxs[2]];
        let mut bottomcenter = [
            origin[0] + 0.5 * mids[0],
            origin[1] + 0.5 * mids[1],
            origin[2] + 0.5 * mids[2],
        ];
        bottomcenter[2] = reach.start[2];
        bottomcenter
    }

    /// `BotFuncBobStartEnd` (be_ai_move.c:2223-2273): func_bobbing
    /// travel endpoints and current origin, decoded from the
    /// reachability's packed `facenum`/`edgenum`. Returns
    /// `(start, end, origin)`; with no mover entity C zeroes
    /// start/end and leaves origin unwritten — here origin is zero.
    pub fn func_bob_start_end(&self, reach: &Reachability) -> (Vec3, Vec3, Vec3) {
        let modelnum = reach.facenum & 0x0000_ffff;
        let Some(mut origin) = self.world.origin_of_mover_with_model_num(modelnum) else {
            return ([0.0; 3], [0.0; 3], [0.0; 3]);
        };
        let (mins, maxs, _origin) = self.world.bsp_model_mins_maxs_origin(modelnum, [0.0; 3]);
        let mid = [
            0.5 * (mins[0] + maxs[0]),
            0.5 * (mins[1] + maxs[1]),
            0.5 * (mins[2] + maxs[2]),
        ];
        let mut start = mid;
        let mut end = mid;
        let spawnflags = reach.facenum >> 16;
        let mut num0 = reach.edgenum >> 16;
        if num0 > 0x0000_7fff {
            num0 |= -65536; // 0xFFFF0000 sign extension
        }
        let mut num1 = reach.edgenum & 0x0000_ffff;
        if num1 > 0x0000_7fff {
            num1 |= -65536;
        }
        // QUIRK: only the travel axis accumulates the mover origin;
        // the other two are set to the model mid outright
        // (be_ai_move.c:2253-2271).
        if spawnflags & 1 != 0 {
            start[0] = num0 as f32;
            end[0] = num1 as f32;
            origin[0] += mid[0];
            origin[1] = mid[1];
            origin[2] = mid[2];
        } else if spawnflags & 2 != 0 {
            start[1] = num0 as f32;
            end[1] = num1 as f32;
            origin[0] = mid[0];
            origin[1] += mid[1];
            origin[2] = mid[2];
        } else {
            start[2] = num0 as f32;
            end[2] = num1 as f32;
            origin[0] = mid[0];
            origin[1] = mid[1];
            origin[2] += mid[2];
        }
        (start, end, origin)
    }

    /// `BotOnTopOfEntity` (be_ai_move.c:547-559): entity 3 units
    /// below the bot, or -1. QUIRK: the trace fraction is not
    /// checked; only `startsolid` and the entity number matter.
    pub fn on_top_of_entity(&self, ms: &MoveState) -> i32 {
        let (mins, maxs) = presence_type_bounding_box(ms.presencetype);
        let mut end = ms.origin;
        end[2] -= 3.0;
        let trace = self.world.trace_bsp_ent(
            ms.origin,
            Some(mins),
            Some(maxs),
            end,
            ms.entitynum,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        if !trace.startsolid && trace.ent != ENTITYNUM_WORLD && trace.ent != ENTITYNUM_NONE {
            return trace.ent;
        }
        -1
    }

    /// `BotValidTravel` (be_ai_move.c:567-574): travel type and
    /// destination area contents both allowed by `travelflags`.
    /// (`origin` is unused in C too.)
    pub fn valid_travel(&self, _origin: Vec3, reach: &Reachability, travelflags: i32) -> bool {
        if travel_flag_for_type(reach.traveltype) & !travelflags != 0 {
            return false;
        }
        if area_contents_travel_flags(self.aas, reach.areanum) & !travelflags != 0 {
            return false;
        }
        true
    }

    /// `BotAddToAvoidReach` (be_ai_move.c:581-606): remember a
    /// reachability to avoid for `avoidtime` seconds, counting
    /// tries while a previous avoidance is still live.
    pub fn add_to_avoid_reach(&self, ms: &mut MoveState, number: i32, avoidtime: f32) {
        for i in 0..MAX_AVOIDREACH {
            if ms.avoidreach[i] == number {
                if ms.avoidreachtimes[i] > self.now {
                    ms.avoidreachtries[i] += 1;
                } else {
                    ms.avoidreachtries[i] = 1;
                }
                ms.avoidreachtimes[i] = self.now + avoidtime;
                return;
            }
        }
        for i in 0..MAX_AVOIDREACH {
            if ms.avoidreachtimes[i] < self.now {
                ms.avoidreach[i] = number;
                ms.avoidreachtimes[i] = self.now + avoidtime;
                ms.avoidreachtries[i] = 1;
                return;
            }
        }
    }

    /// `BotGetReachabilityToGoal` (be_ai_move.c:742-811): best next
    /// reachability from `areanum` toward `goal` under
    /// `travelflags`, 0 when none. Sets
    /// `MOVERESULT_BLOCKEDBYAVOIDSPOT` in `resultflags` when an
    /// avoid spot vetoed a candidate.
    #[allow(clippy::too_many_arguments)]
    pub fn get_reachability_to_goal(
        &mut self,
        origin: Vec3,
        areanum: i32,
        lastgoalareanum: i32,
        lastareanum: i32,
        avoidreach: &[i32; MAX_AVOIDREACH],
        avoidreachtimes: &[f32; MAX_AVOIDREACH],
        avoidreachtries: &[i32; MAX_AVOIDREACH],
        goal: &MoveGoal,
        travelflags: i32,
        avoidspots: &[AvoidSpot],
        resultflags: Option<&mut i32>,
    ) -> i32 {
        if areanum == 0 {
            return 0;
        }
        let mut travelflags = travelflags;
        if area_do_not_enter(self.aas, areanum) || area_do_not_enter(self.aas, goal.areanum) {
            travelflags |= TFL_DONOTENTER;
        }
        let mut besttime = 0;
        let mut bestreachnum = 0;
        let mut resultflags = resultflags;
        let mut reachnum = next_area_reachability(self.aas, areanum, 0);
        while reachnum != 0 {
            // Avoided reachabilities block only after
            // AVOIDREACH_TRIES tries (be_ai_move.c:765-776).
            let mut avoided = false;
            for i in 0..MAX_AVOIDREACH {
                if avoidreach[i] == reachnum && avoidreachtimes[i] >= self.now {
                    avoided = avoidreachtries[i] > AVOIDREACH_TRIES;
                    break;
                }
            }
            if !avoided {
                let reach = reachability_from_num(self.aas, reachnum);
                // Don't go back to the previous area for the same
                // goal (be_ai_move.c:781).
                if !(lastgoalareanum == goal.areanum && reach.areanum == lastareanum)
                    && self.valid_travel(origin, &reach, travelflags)
                {
                    let mut t = self.router.travel_time_to_goal_area(
                        reach.areanum,
                        Some(reach.end),
                        goal.areanum,
                        travelflags,
                    );
                    if t != 0 {
                        if avoid_spots(origin, &reach, avoidspots) != AVOID_CLEAR {
                            if let Some(flags) = resultflags.as_deref_mut() {
                                *flags |= MOVERESULT_BLOCKEDBYAVOIDSPOT;
                            }
                        } else {
                            t += i32::from(reach.traveltime);
                            if besttime == 0 || t < besttime {
                                besttime = t;
                                bestreachnum = reachnum;
                            }
                        }
                    }
                }
            }
            reachnum = next_area_reachability(self.aas, areanum, reachnum);
        }
        bestreachnum
    }

    /// `BotMovementViewTarget` (be_ai_move.c:840-886): point
    /// `lookahead` units along the current route, for view focus.
    /// `None` is C's `qfalse` (no last reachability / no goal /
    /// route ended first). Never looks past a teleporter or weapon
    /// jump; jumppad/elevator/funcbob segments add no distance.
    pub fn movement_view_target(
        &mut self,
        ms: &MoveState,
        goal: Option<&MoveGoal>,
        travelflags: i32,
        lookahead: f32,
    ) -> Option<Vec3> {
        let goal = goal?;
        if ms.lastreachnum == 0 {
            return None;
        }
        let mut reachnum = ms.lastreachnum;
        let mut end = ms.origin;
        let mut lastareanum = ms.lastareanum;
        let mut dist = 0.0f32;
        let mut target = [0.0; 3];
        // C loops while dist < lookahead; the cap only bites a
        // zero-length reachability cycle C would spin on.
        for _ in 0..100_000 {
            if reachnum == 0 || dist >= lookahead {
                break;
            }
            let reach = reachability_from_num(self.aas, reachnum);
            if add_to_target(end, reach.start, lookahead, &mut dist, &mut target) {
                return Some(target);
            }
            match reach.traveltype & TRAVELTYPE_MASK {
                TRAVEL_TELEPORT | TRAVEL_ROCKETJUMP | TRAVEL_BFGJUMP => return Some(target),
                TRAVEL_JUMPPAD | TRAVEL_ELEVATOR | TRAVEL_FUNCBOB => {}
                _ => {
                    if add_to_target(reach.start, reach.end, lookahead, &mut dist, &mut target) {
                        return Some(target);
                    }
                }
            }
            reachnum = self.get_reachability_to_goal(
                reach.end,
                reach.areanum,
                ms.lastgoalareanum,
                lastareanum,
                &ms.avoidreach,
                &ms.avoidreachtimes,
                &ms.avoidreachtries,
                goal,
                travelflags,
                &[],
                None,
            );
            end = reach.end;
            lastareanum = reach.areanum;
            if lastareanum == goal.areanum {
                add_to_target(reach.end, goal.origin, lookahead, &mut dist, &mut target);
                return Some(target);
            }
        }
        None
    }

    /// `BotVisible` (be_ai_move.c:894-901): unobstructed BSP trace.
    pub fn visible(&self, ent: i32, eye: Vec3, target: Vec3) -> bool {
        let trace = self.world.trace_bsp_ent(
            eye,
            None,
            None,
            target,
            ent,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        trace.fraction >= 1.0
    }

    /// `BotPredictVisiblePosition` (be_ai_move.c:908-963): first
    /// reachability start/end along the route to `goal` that is
    /// visible from the goal, within 20 hops.
    pub fn predict_visible_position(
        &mut self,
        origin: Vec3,
        areanum: i32,
        goal: Option<&MoveGoal>,
        travelflags: i32,
    ) -> Option<Vec3> {
        let goal = goal?;
        if areanum == 0 || goal.areanum == 0 {
            return None;
        }
        // C memsets only avoidreach; times/tries are read solely
        // for a matching reachnum, which 0 never is.
        let avoidreach = [0; MAX_AVOIDREACH];
        let avoidreachtimes = [0.0; MAX_AVOIDREACH];
        let avoidreachtries = [0; MAX_AVOIDREACH];
        let mut areanum = areanum;
        let mut lastareanum = areanum;
        let mut end = origin;
        for _ in 0..20 {
            if areanum == goal.areanum {
                break;
            }
            let reachnum = self.get_reachability_to_goal(
                end,
                areanum,
                goal.areanum,
                lastareanum,
                &avoidreach,
                &avoidreachtimes,
                &avoidreachtries,
                goal,
                travelflags,
                &[],
                None,
            );
            if reachnum == 0 {
                return None;
            }
            let reach = reachability_from_num(self.aas, reachnum);
            if self.visible(goal.entitynum, goal.origin, reach.start) {
                return Some(reach.start);
            }
            if self.visible(goal.entitynum, goal.origin, reach.end) {
                return Some(reach.end);
            }
            if reach.areanum == goal.areanum {
                return Some(reach.end);
            }
            lastareanum = areanum;
            areanum = reach.areanum;
            end = reach.end;
        }
        None
    }

    /// `BotCheckBlocked` (be_ai_move.c:1279-1320): flag `result`
    /// blocked when an entity obstructs 3 units ahead, or (with
    /// `checkbottom`, outside a reachability area) the bot stands
    /// on an entity.
    pub fn check_blocked(
        &self,
        ms: &MoveState,
        dir: Vec3,
        checkbottom: bool,
        result: &mut MoveResult,
    ) {
        let (mut mins, mut maxs) = presence_type_bounding_box(ms.presencetype);
        if dir[2].abs() < 0.7 {
            mins[2] += self.libvars.sv.sv_maxstep;
            maxs[2] -= 10.0;
        }
        let end = [
            ms.origin[0] + 3.0 * dir[0],
            ms.origin[1] + 3.0 * dir[1],
            ms.origin[2] + 3.0 * dir[2],
        ];
        let trace = self.world.trace_bsp_ent(
            ms.origin,
            Some(mins),
            Some(maxs),
            end,
            ms.entitynum,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY,
        );
        if !trace.startsolid && trace.ent != ENTITYNUM_WORLD && trace.ent != ENTITYNUM_NONE {
            result.blocked = true;
            result.blockentity = trace.ent;
        } else if checkbottom && self.area_reachability(ms.areanum) == 0 {
            let (mins, maxs) = presence_type_bounding_box(ms.presencetype);
            let mut end = ms.origin;
            end[2] -= 3.0;
            let trace = self.world.trace_bsp_ent(
                ms.origin,
                Some(mins),
                Some(maxs),
                end,
                ms.entitynum,
                CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
            );
            if !trace.startsolid && trace.ent != ENTITYNUM_WORLD && trace.ent != ENTITYNUM_NONE {
                result.blocked = true;
                result.blockentity = trace.ent;
                result.flags |= MOVERESULT_ONTOPOFOBSTACLE;
            }
        }
    }

    /// `BotCheckBarrierJump` with its EA side effects
    /// (be_ai_move.c:1046-1090): on success, jump + move at `speed`
    /// and set `MFL_BARRIERJUMP`. The pure check is M2's
    /// [`check_barrier_jump`].
    pub fn check_barrier_jump(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        dir: Vec3,
        speed: f32,
    ) -> bool {
        match check_barrier_jump(
            self.world,
            &self.libvars.sv,
            ms.origin,
            ms.entitynum,
            ms.thinktime,
            dir,
            speed,
        ) {
            Some(hordir) => {
                ea.jump();
                ea.move_(hordir, speed);
                ms.moveflags |= MFL_BARRIERJUMP;
                true
            }
            None => false,
        }
    }

    /// `BotSwimInDirection` (be_ai_move.c:1096-1105).
    pub fn swim_in_direction(
        &self,
        _ms: &MoveState,
        ea: &mut ElementaryActions,
        dir: Vec3,
        speed: f32,
        _move_type: i32,
    ) -> bool {
        ea.move_(swim_direction(dir), speed);
        true
    }

    /// `BotWalkInDirection` (be_ai_move.c:1111-1220): predict the
    /// walk/jump and only commit the elementary actions when the
    /// prediction is safe and actually moves. Returns whether
    /// movement was performed (airborne counts as performed).
    pub fn walk_in_direction(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        dir: Vec3,
        speed: f32,
        move_type: i32,
    ) -> bool {
        if on_ground(
            self.world,
            &self.phys,
            ms.origin,
            ms.presencetype,
            ms.entitynum,
        ) {
            ms.moveflags |= MFL_ONGROUND;
        }
        if ms.moveflags & MFL_ONGROUND != 0 {
            if self.check_barrier_jump(ms, ea, dir, speed) {
                return true;
            }
            ms.moveflags &= !MFL_BARRIERJUMP;
            let presencetype = if move_type & MOVE_CROUCH != 0 && move_type & MOVE_JUMP == 0 {
                PRESENCE_CROUCH
            } else {
                PRESENCE_NORMAL
            };
            let mut hordir = [dir[0], dir[1], 0.0];
            normalize(&mut hordir);
            let mut move_type = move_type;
            if move_type & MOVE_JUMP == 0
                && gap_distance(
                    self.world,
                    &self.libvars.sv,
                    ms.origin,
                    hordir,
                    ms.entitynum,
                ) > 0.0
            {
                move_type |= MOVE_JUMP;
            }
            let mut cmdmove = [hordir[0] * speed, hordir[1] * speed, hordir[2] * speed];
            let (maxframes, cmdframes, stopevent);
            if move_type & MOVE_JUMP != 0 {
                cmdmove[2] = 400.0;
                // PREDICTIONTIME_JUMP / 0.1 as C's int conversion.
                maxframes = (PREDICTIONTIME_JUMP / 0.1) as i32;
                cmdframes = 1;
                stopevent = SE_HITGROUND
                    | SE_HITGROUNDDAMAGE
                    | SE_ENTERWATER
                    | SE_ENTERSLIME
                    | SE_ENTERLAVA;
            } else {
                maxframes = 2;
                cmdframes = 2;
                stopevent = SE_HITGROUNDDAMAGE | SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA;
            }
            let mut origin = ms.origin;
            origin[2] += 0.5;
            let params = PredictParams {
                entnum: ms.entitynum,
                origin,
                presencetype,
                onground: true,
                velocity: ms.velocity,
                cmdmove,
                cmdframes,
                maxframes,
                frametime: 0.1,
                stopevent,
                stopareanum: 0,
            };
            // C reads the zeroed move struct when prediction bails
            // out (be_aas_move.c endless-loop guard).
            let mv = predict_client_movement(self.world, &self.phys, &params).unwrap_or_default();
            if mv.frames >= maxframes && move_type & MOVE_JUMP != 0 {
                return false;
            }
            if mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE) != 0 {
                return false;
            }
            if mv.stopevent & SE_HITGROUND != 0 {
                let tmpdir = normalize2(mv.velocity);
                if gap_distance(
                    self.world,
                    &self.libvars.sv,
                    mv.endpos,
                    tmpdir,
                    ms.entitynum,
                ) > 0.0
                {
                    return false;
                }
                if gap_distance(
                    self.world,
                    &self.libvars.sv,
                    mv.endpos,
                    hordir,
                    ms.entitynum,
                ) > 0.0
                {
                    return false;
                }
            }
            let tmpdir = [
                mv.endpos[0] - ms.origin[0],
                mv.endpos[1] - ms.origin[1],
                0.0,
            ];
            if length(tmpdir) < speed * ms.thinktime * 0.5 {
                return false;
            }
            if move_type & MOVE_JUMP != 0 {
                ea.jump();
            }
            if move_type & MOVE_CROUCH != 0 {
                ea.crouch();
            }
            ea.move_(hordir, speed);
            true
        } else {
            if ms.moveflags & MFL_BARRIERJUMP != 0 && ms.velocity[2] < 50.0 {
                ea.move_(dir, speed);
            }
            true
        }
    }

    /// `BotMoveInDirection` (be_ai_move.c:1228-1242).
    pub fn move_in_direction(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        dir: Vec3,
        speed: f32,
        move_type: i32,
    ) -> bool {
        if swimming(self.world, ms.origin) {
            self.swim_in_direction(ms, ea, dir, speed, move_type)
        } else {
            self.walk_in_direction(ms, ea, dir, speed, move_type)
        }
    }
}

/// C `atoi`: leading whitespace, optional sign, digits; 0 if none.
fn atoi_c(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut sign = 1i64;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        if bytes[i] == b'-' {
            sign = -1;
        }
        i += 1;
    }
    let mut value: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value * 10 + i64::from(bytes[i] - b'0');
        i += 1;
    }
    (sign * value) as i32
}

/// `DistanceFromLineSquared` (be_ai_move.c:613-631) with
/// `AAS_ProjectPointOntoVector` (be_aas_main.c:204-213).
fn distance_from_line_squared(p: Vec3, lp1: Vec3, lp2: Vec3) -> f32 {
    let pvec = sub(p, lp1);
    let mut vec = sub(lp2, lp1);
    normalize(&mut vec);
    let d = dot(pvec, vec);
    let proj = [
        lp1[0] + d * vec[0],
        lp1[1] + d * vec[1],
        lp1[2] + d * vec[2],
    ];
    for j in 0..3 {
        if (proj[j] > lp1[j] && proj[j] > lp2[j]) || (proj[j] < lp1[j] && proj[j] < lp2[j]) {
            let dir = if (proj[j] - lp1[j]).abs() < (proj[j] - lp2[j]).abs() {
                sub(p, lp1)
            } else {
                sub(p, lp2)
            };
            return dot(dir, dir);
        }
    }
    let dir = sub(p, proj);
    dot(dir, dir)
}

fn vector_distance_squared(p1: Vec3, p2: Vec3) -> f32 {
    let dir = sub(p2, p1);
    dot(dir, dir)
}

/// `BotAvoidSpots` (be_ai_move.c:651-709): the avoid type vetoing
/// this reachability, `AVOID_CLEAR` when none does. Note any
/// nonzero type blocks in the caller, `AVOID_DONTBLOCK` included.
pub fn avoid_spots(origin: Vec3, reach: &Reachability, avoidspots: &[AvoidSpot]) -> i32 {
    let checkbetween = matches!(
        reach.traveltype & TRAVELTYPE_MASK,
        TRAVEL_WALK
            | TRAVEL_CROUCH
            | TRAVEL_BARRIERJUMP
            | TRAVEL_LADDER
            | TRAVEL_SWIM
            | TRAVEL_WATERJUMP
    ) || !matches!(
        reach.traveltype & TRAVELTYPE_MASK,
        TRAVEL_WALKOFFLEDGE
            | TRAVEL_JUMP
            | TRAVEL_TELEPORT
            | TRAVEL_ELEVATOR
            | TRAVEL_GRAPPLEHOOK
            | TRAVEL_ROCKETJUMP
            | TRAVEL_BFGJUMP
            | TRAVEL_JUMPPAD
            | TRAVEL_FUNCBOB
    );
    let mut spot_type = AVOID_CLEAR;
    for spot in avoidspots {
        let squaredradius = spot.radius * spot.radius;
        let mut squareddist = distance_from_line_squared(spot.origin, origin, reach.start);
        if squareddist < squaredradius && vector_distance_squared(spot.origin, origin) > squareddist
        {
            spot_type = spot.spot_type;
        } else if checkbetween {
            squareddist = distance_from_line_squared(spot.origin, reach.start, reach.end);
            if squareddist < squaredradius
                && vector_distance_squared(spot.origin, reach.start) > squareddist
            {
                spot_type = spot.spot_type;
            }
        } else {
            // QUIRK (C bug, preserved): the distance to reach.end
            // is computed and discarded (be_ai_move.c:695); the
            // test below reuses the origin->start distance.
            let _ = vector_distance_squared(spot.origin, reach.end);
            if squareddist < squaredradius
                && vector_distance_squared(spot.origin, reach.start) > squareddist
            {
                spot_type = spot.spot_type;
            }
        }
        if spot_type == AVOID_ALWAYS {
            return spot_type;
        }
    }
    spot_type
}

/// `BotAddToTarget` (be_ai_move.c:819-832): advance `target` along
/// `start`->`end` until `dist` reaches `maxdist`; true when the
/// lookahead is exhausted inside this segment.
fn add_to_target(start: Vec3, end: Vec3, maxdist: f32, dist: &mut f32, target: &mut Vec3) -> bool {
    let mut dir = sub(end, start);
    let curdist = normalize(&mut dir);
    if *dist + curdist < maxdist {
        *target = end;
        *dist += curdist;
        false
    } else {
        let advance = maxdist - *dist;
        *target = [
            start[0] + advance * dir[0],
            start[1] + advance * dir[1],
            start[2] + advance * dir[2],
        ];
        *dist = maxdist;
        true
    }
}

/// `BotReachabilityTime` (be_ai_move.c:2915-2938): seconds before
/// a reachability of this type times out.
pub fn reachability_time(reach: &Reachability) -> i32 {
    match reach.traveltype & TRAVELTYPE_MASK {
        TRAVEL_WALK | TRAVEL_CROUCH | TRAVEL_BARRIERJUMP | TRAVEL_WALKOFFLEDGE | TRAVEL_JUMP
        | TRAVEL_SWIM | TRAVEL_WATERJUMP | TRAVEL_TELEPORT => 5,
        TRAVEL_LADDER | TRAVEL_ROCKETJUMP | TRAVEL_BFGJUMP => 6,
        TRAVEL_ELEVATOR | TRAVEL_JUMPPAD | TRAVEL_FUNCBOB => 10,
        TRAVEL_GRAPPLEHOOK => 8,
        _ => 8,
    }
}

// ---------------------------------------------------------------------------
// Travel executors (be_ai_move.c:1327-2914)
// ---------------------------------------------------------------------------

impl<'a, 'r, 'w, W: MoveWorld, R: FnMut() -> f32> MoveAi<'a, 'r, 'w, W, R> {
    /// `BotTravel_Walk` (be_ai_move.c:1327-1372).
    pub fn travel_walk(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut hordir = [
            reach.start[0] - ms.origin[0],
            reach.start[1] - ms.origin[1],
            0.0,
        ];
        let mut dist = normalize(&mut hordir);
        self.check_blocked(ms, hordir, true, &mut result);
        if dist < 10.0 {
            hordir = [
                reach.end[0] - ms.origin[0],
                reach.end[1] - ms.origin[1],
                0.0,
            ];
            dist = normalize(&mut hordir);
        }
        if self.world.area_presence_type(reach.areanum) & PRESENCE_NORMAL == 0 && dist < 20.0 {
            ea.crouch();
        }
        let gapdist = gap_distance(
            self.world,
            &self.libvars.sv,
            ms.origin,
            hordir,
            ms.entitynum,
        );
        let speed = if ms.moveflags & MFL_WALK != 0 {
            ea.walk();
            if gapdist > 0.0 {
                200.0 - (180.0 - gapdist)
            } else {
                200.0
            }
        } else if gapdist > 0.0 {
            400.0 - (360.0 - 2.0 * gapdist)
        } else {
            400.0
        };
        ea.move_(hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_Walk` (be_ai_move.c:1381-1408). Not used by
    /// the dispatch (airborne walk re-runs `BotTravel_Walk`,
    /// be_ai_move.c:3401); kept for parity.
    pub fn finish_travel_walk(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut hordir = [
            reach.end[0] - ms.origin[0],
            reach.end[1] - ms.origin[1],
            0.0,
        ];
        let mut dist = normalize(&mut hordir);
        if dist > 100.0 {
            dist = 100.0;
        }
        let speed = 400.0 - (400.0 - 3.0 * dist);
        ea.move_(hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_Crouch` (be_ai_move.c:1417-1437).
    pub fn travel_crouch(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut hordir = [
            reach.end[0] - ms.origin[0],
            reach.end[1] - ms.origin[1],
            0.0,
        ];
        normalize(&mut hordir);
        self.check_blocked(ms, hordir, true, &mut result);
        ea.crouch();
        ea.move_(hordir, 400.0);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_BarrierJump` (be_ai_move.c:1446-1471): approach,
    /// then jump when within 9 units (no move action that think).
    pub fn travel_barrier_jump(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut hordir = [
            reach.start[0] - ms.origin[0],
            reach.start[1] - ms.origin[1],
            0.0,
        ];
        let mut dist = normalize(&mut hordir);
        self.check_blocked(ms, hordir, true, &mut result);
        if dist < 9.0 {
            ea.jump();
        } else {
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            ea.move_(hordir, speed);
        }
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_BarrierJump` (be_ai_move.c:1480-1497).
    /// QUIRK: `hordir` is not normalized here.
    pub fn finish_travel_barrier_jump(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if ms.velocity[2] < 250.0 {
            let hordir = [
                reach.end[0] - ms.origin[0],
                reach.end[1] - ms.origin[1],
                0.0,
            ];
            self.check_blocked(ms, hordir, true, &mut result);
            ea.move_(hordir, 400.0);
            result.movedir = hordir;
        }
        result
    }

    /// `BotTravel_Swim` (be_ai_move.c:1506-1522). QUIRK: the
    /// comment says reachability end; the code swims to its start.
    pub fn travel_swim(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut dir = sub(reach.start, ms.origin);
        normalize(&mut dir);
        self.check_blocked(ms, dir, true, &mut result);
        ea.move_(dir, 400.0);
        result.movedir = dir;
        result.ideal_viewangles = vector2angles(dir);
        result.flags |= MOVERESULT_SWIMVIEW;
        result
    }

    /// `BotTravel_WaterJump` (be_ai_move.c:1531-1555): one
    /// `crandom()` draw lifts the view direction.
    pub fn travel_water_jump(
        &mut self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut dir = sub(reach.end, ms.origin);
        let mut hordir = dir;
        hordir[2] = 0.0;
        dir[2] += 15.0 + self.crandom() * 40.0;
        normalize(&mut dir);
        let dist = normalize(&mut hordir);
        ea.move_forward();
        if dist < 40.0 {
            ea.move_up();
        }
        result.ideal_viewangles = vector2angles(dir);
        result.flags |= MOVERESULT_MOVEMENTVIEW;
        result.movedir = dir;
        result
    }

    /// `BotFinishTravel_WaterJump` (be_ai_move.c:1564-1589): three
    /// `crandom()` draws jitter the swim direction, in x/y/z order.
    /// QUIRK: `EA_Move` gets the unnormalized direction.
    pub fn finish_travel_water_jump(
        &mut self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if ms.moveflags & MFL_WATERJUMP != 0 {
            return result;
        }
        let mut pnt = ms.origin;
        pnt[2] -= 32.0;
        if self.world.point_contents(pnt) & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER) == 0 {
            return result;
        }
        let mut dir = sub(reach.end, ms.origin);
        dir[0] += self.crandom() * 10.0;
        dir[1] += self.crandom() * 10.0;
        dir[2] += 70.0 + self.crandom() * 10.0;
        ea.move_(dir, 400.0);
        result.ideal_viewangles = vector2angles(dir);
        result.flags |= MOVERESULT_MOVEMENTVIEW;
        result.movedir = dir;
        result
    }

    /// `BotTravel_WalkOffLedge` (be_ai_move.c:1598-1651).
    pub fn travel_walk_off_ledge(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut dir = sub(reach.start, ms.origin);
        normalize(&mut dir);
        self.check_blocked(ms, dir, true, &mut result);
        let mut dir = sub(reach.end, reach.start);
        dir[2] = 0.0;
        let reachhordist = length(dir);
        let mut hordir = [
            reach.start[0] - ms.origin[0],
            reach.start[1] - ms.origin[1],
            0.0,
        ];
        let mut dist = normalize(&mut hordir);
        let speed;
        if dist < 48.0 {
            hordir = [
                reach.end[0] - ms.origin[0],
                reach.end[1] - ms.origin[1],
                0.0,
            ];
            normalize(&mut hordir);
            if reachhordist < 20.0 {
                speed = 100.0;
            } else {
                let (possible, horspeed) =
                    horizontal_velocity_for_jump(&self.phys, 0.0, reach.start, reach.end);
                speed = if possible { horspeed } else { 400.0 };
            }
        } else if reachhordist < 20.0 {
            if dist > 64.0 {
                dist = 64.0;
            }
            speed = 400.0 - (256.0 - 4.0 * dist);
        } else {
            speed = 400.0;
        }
        self.check_blocked(ms, hordir, true, &mut result);
        ea.move_(hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_WalkOffLedge` (be_ai_move.c:1697-1725).
    pub fn finish_travel_walk_off_ledge(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let dir = sub(reach.end, ms.origin);
        self.check_blocked(ms, dir, true, &mut result);
        let mut v = dir;
        v[2] = 0.0;
        let dist = normalize(&mut v);
        let end = if dist > 16.0 {
            [
                reach.end[0] + 16.0 * v[0],
                reach.end[1] + 16.0 * v[1],
                reach.end[2] + 16.0 * v[2],
            ]
        } else {
            reach.end
        };
        let (possible, mut hordir, mut speed) =
            air_control(&self.libvars.sv, ms.origin, ms.velocity, end);
        if !possible {
            hordir = dir;
            hordir[2] = 0.0;
            speed = 400.0;
        }
        ea.move_(hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_Jump` (be_ai_move.c:1854-1916, the third, active
    /// version): run up from `AAS_JumpReachRunStart`, jump inside
    /// 24 units of the start (delayed jump inside 32).
    pub fn travel_jump(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let runstart = jump_reach_run_start(self.world, &self.phys, reach.start, reach.end);
        let mut hordir = [
            runstart[0] - reach.start[0],
            runstart[1] - reach.start[1],
            0.0,
        ];
        normalize(&mut hordir);
        let mut start = reach.start;
        start[2] += 1.0;
        let mut runstart = [
            reach.start[0] + 80.0 * hordir[0],
            reach.start[1] + 80.0 * hordir[1],
            reach.start[2] + 80.0 * hordir[2],
        ];
        // Shorten the run-up where it leaves the reachability area.
        let mut gapdist = 0;
        while gapdist < 80 {
            let mut end = [
                start[0] + (gapdist + 10) as f32 * hordir[0],
                start[1] + (gapdist + 10) as f32 * hordir[1],
                start[2] + (gapdist + 10) as f32 * hordir[2],
            ];
            end[2] += 1.0;
            if self.world.point_area_num(end) != ms.reachareanum {
                break;
            }
            gapdist += 10;
        }
        if gapdist < 80 {
            runstart = [
                reach.start[0] + gapdist as f32 * hordir[0],
                reach.start[1] + gapdist as f32 * hordir[1],
                reach.start[2] + gapdist as f32 * hordir[2],
            ];
        }
        let mut dir1 = sub(ms.origin, reach.start);
        dir1[2] = 0.0;
        let dist1 = normalize(&mut dir1);
        let mut dir2 = sub(ms.origin, runstart);
        dir2[2] = 0.0;
        let mut dist2 = normalize(&mut dir2);
        if dot(dir1, dir2) < -0.8 || dist2 < 5.0 {
            // Between jump start and run start: go for the end.
            hordir = [
                reach.end[0] - ms.origin[0],
                reach.end[1] - ms.origin[1],
                0.0,
            ];
            normalize(&mut hordir);
            if dist1 < 24.0 {
                ea.jump();
            } else if dist1 < 32.0 {
                ea.delayed_jump();
            }
            ea.move_(hordir, 600.0);
            ms.jumpreach = ms.lastreachnum;
        } else {
            hordir = [runstart[0] - ms.origin[0], runstart[1] - ms.origin[1], 0.0];
            normalize(&mut hordir);
            if dist2 > 80.0 {
                dist2 = 80.0;
            }
            let speed = 400.0 - (400.0 - 5.0 * dist2);
            ea.move_(hordir, speed);
        }
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_Jump` (be_ai_move.c:1925-1950).
    pub fn finish_travel_jump(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if ms.jumpreach == 0 {
            return result;
        }
        let mut hordir = [
            reach.end[0] - ms.origin[0],
            reach.end[1] - ms.origin[1],
            0.0,
        ];
        let dist = normalize(&mut hordir);
        let mut hordir2 = [
            reach.end[0] - reach.start[0],
            reach.end[1] - reach.start[1],
            0.0,
        ];
        normalize(&mut hordir2);
        if dot(hordir, hordir2) < -0.5 && dist < 24.0 {
            return result;
        }
        ea.move_(hordir, 800.0);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_Ladder` (be_ai_move.c:1959-2007): face along the
    /// ladder (view z tripled) and move forward; the approach
    /// branch is commented out in C.
    pub fn travel_ladder(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let (dir, viewdir) = ladder_travel_directions(reach.end, ms.origin);
        result.ideal_viewangles = vector2angles(viewdir);
        ea.move_([0.0; 3], 0.0);
        ea.move_forward();
        result.flags |= MOVERESULT_MOVEMENTVIEW;
        result.movedir = dir;
        result
    }

    /// `BotTravel_Teleport` (be_ai_move.c:2014-2036).
    pub fn travel_teleport(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if ms.moveflags & MFL_TELEPORTED != 0 {
            return result;
        }
        let mut hordir = sub(reach.start, ms.origin);
        if ms.moveflags & MFL_SWIMMING == 0 {
            hordir[2] = 0.0;
        }
        let dist = normalize(&mut hordir);
        self.check_blocked(ms, hordir, true, &mut result);
        if dist < 30.0 {
            ea.move_(hordir, 200.0);
        } else {
            ea.move_(hordir, 400.0);
        }
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        result.movedir = hordir;
        result
    }
}

impl<'a, 'r, 'w, W: MoveWorld, R: FnMut() -> f32> MoveAi<'a, 'r, 'w, W, R> {
    /// `BotTravel_Elevator` (be_ai_move.c:2044-2186).
    pub fn travel_elevator(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if self.on_mover(ms.origin, ms.entitynum, reach) {
            if (ms.origin[2] - reach.end[2]).abs() < self.libvars.sv.sv_maxbarrier {
                // Near the top: move to the end point.
                let mut hordir = sub(reach.end, ms.origin);
                hordir[2] = 0.0;
                normalize(&mut hordir);
                if !self.check_barrier_jump(ms, ea, hordir, 100.0) {
                    ea.move_(hordir, 400.0);
                }
                result.movedir = hordir;
            } else {
                let bottomcenter = self.mover_bottom_center(reach);
                let mut hordir = sub(bottomcenter, ms.origin);
                hordir[2] = 0.0;
                let mut dist = normalize(&mut hordir);
                if dist > 10.0 {
                    if dist > 100.0 {
                        dist = 100.0;
                    }
                    let speed = 400.0 - (400.0 - 4.0 * dist);
                    ea.move_(hordir, speed);
                    result.movedir = hordir;
                }
            }
            return result;
        }
        // Not on the elevator.
        let dir = sub(reach.end, ms.origin);
        let mut dist = length(dir);
        if dist < 64.0 {
            // Very near the end: just go there and stop using this
            // reachability.
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            let barrier_ok =
                ms.moveflags & MFL_SWIMMING != 0 || !self.check_barrier_jump(ms, ea, dir, 50.0);
            if barrier_ok && speed > 5.0 {
                ea.move_(dir, speed);
            }
            result.movedir = dir;
            if ms.moveflags & MFL_SWIMMING != 0 {
                result.flags |= MOVERESULT_SWIMVIEW;
            }
            ms.reachability_time = 0.0;
            return result;
        }
        let mut dir1 = sub(reach.start, ms.origin);
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir1[2] = 0.0;
        }
        let dist1 = normalize(&mut dir1);
        if !self.mover_down(reach) {
            // Wait at the start for the elevator to come down.
            let mut dist = dist1;
            let dir = dir1;
            self.check_blocked(ms, dir, false, &mut result);
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            // QUIRK: a swimming bot gets no move action here at all
            // (the `!swimming && !barrier` gate, be_ai_move.c:2130).
            let barrier_ok =
                ms.moveflags & MFL_SWIMMING == 0 && !self.check_barrier_jump(ms, ea, dir, 50.0);
            if barrier_ok && speed > 5.0 {
                ea.move_(dir, speed);
            }
            result.movedir = dir;
            if ms.moveflags & MFL_SWIMMING != 0 {
                result.flags |= MOVERESULT_SWIMVIEW;
            }
            result.result_type = RESULTTYPE_ELEVATORUP;
            result.flags |= MOVERESULT_WAITING;
            return result;
        }
        let bottomcenter = self.mover_bottom_center(reach);
        let mut dir2 = sub(bottomcenter, ms.origin);
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir2[2] = 0.0;
        }
        let dist2 = normalize(&mut dir2);
        let (mut dist, dir) = if dist1 < 20.0 || dist2 < dist1 || dot(dir1, dir2) < 0.0 {
            (dist2, dir2)
        } else {
            (dist1, dir1)
        };
        self.check_blocked(ms, dir, false, &mut result);
        if dist > 60.0 {
            dist = 60.0;
        }
        let speed = 400.0 - (400.0 - 6.0 * dist);
        if ms.moveflags & MFL_SWIMMING == 0 && !self.check_barrier_jump(ms, ea, dir, 50.0) {
            ea.move_(dir, speed);
        }
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        result
    }

    /// `BotFinishTravel_Elevator` (be_ai_move.c:2194-2214): swim/
    /// drift toward whichever of bottom center / end is vertically
    /// closer. `movedir` is never set.
    pub fn finish_travel_elevator(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let result = MoveResult::default();
        let bottomcenter = self.mover_bottom_center(reach);
        let mut bottomdir = sub(bottomcenter, ms.origin);
        let mut topdir = sub(reach.end, ms.origin);
        if bottomdir[2].abs() < topdir[2].abs() {
            normalize(&mut bottomdir);
            ea.move_(bottomdir, 300.0);
        } else {
            normalize(&mut topdir);
            ea.move_(topdir, 300.0);
        }
        result
    }

    /// `BotTravel_FuncBobbing` (be_ai_move.c:2281-2430).
    pub fn travel_func_bobbing(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let (bob_start, bob_end, bob_origin) = self.func_bob_start_end(reach);
        if self.on_mover(ms.origin, ms.entitynum, reach) {
            if length(sub(bob_origin, bob_end)) < 24.0 {
                let mut hordir = sub(reach.end, ms.origin);
                hordir[2] = 0.0;
                normalize(&mut hordir);
                if !self.check_barrier_jump(ms, ea, hordir, 100.0) {
                    ea.move_(hordir, 400.0);
                }
                result.movedir = hordir;
            } else {
                let bottomcenter = self.mover_bottom_center(reach);
                let mut hordir = sub(bottomcenter, ms.origin);
                hordir[2] = 0.0;
                let mut dist = normalize(&mut hordir);
                if dist > 10.0 {
                    if dist > 100.0 {
                        dist = 100.0;
                    }
                    let speed = 400.0 - (400.0 - 4.0 * dist);
                    ea.move_(hordir, speed);
                    result.movedir = hordir;
                }
            }
            return result;
        }
        // Not on the func_bobbing.
        let dir = sub(reach.end, ms.origin);
        let mut dist = length(dir);
        if dist < 64.0 {
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            let barrier_ok =
                ms.moveflags & MFL_SWIMMING != 0 || !self.check_barrier_jump(ms, ea, dir, 50.0);
            if barrier_ok && speed > 5.0 {
                ea.move_(dir, speed);
            }
            result.movedir = dir;
            if ms.moveflags & MFL_SWIMMING != 0 {
                result.flags |= MOVERESULT_SWIMVIEW;
            }
            ms.reachability_time = 0.0;
            return result;
        }
        let mut dir1 = sub(reach.start, ms.origin);
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir1[2] = 0.0;
        }
        let dist1 = normalize(&mut dir1);
        if length(sub(bob_origin, bob_start)) > 16.0 {
            // Not at its start: wait near the reachability start.
            let mut dist = dist1;
            let dir = dir1;
            self.check_blocked(ms, dir, false, &mut result);
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            let barrier_ok =
                ms.moveflags & MFL_SWIMMING == 0 && !self.check_barrier_jump(ms, ea, dir, 50.0);
            if barrier_ok && speed > 5.0 {
                ea.move_(dir, speed);
            }
            result.movedir = dir;
            if ms.moveflags & MFL_SWIMMING != 0 {
                result.flags |= MOVERESULT_SWIMVIEW;
            }
            result.result_type = RESULTTYPE_WAITFORFUNCBOBBING;
            result.flags |= MOVERESULT_WAITING;
            return result;
        }
        let bottomcenter = self.mover_bottom_center(reach);
        let mut dir2 = sub(bottomcenter, ms.origin);
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir2[2] = 0.0;
        }
        let dist2 = normalize(&mut dir2);
        let (mut dist, dir) = if dist1 < 20.0 || dist2 < dist1 || dot(dir1, dir2) < 0.0 {
            (dist2, dir2)
        } else {
            (dist1, dir1)
        };
        self.check_blocked(ms, dir, false, &mut result);
        if dist > 60.0 {
            dist = 60.0;
        }
        let speed = 400.0 - (400.0 - 6.0 * dist);
        if ms.moveflags & MFL_SWIMMING == 0 && !self.check_barrier_jump(ms, ea, dir, 50.0) {
            ea.move_(dir, speed);
        }
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        result
    }

    /// `BotFinishTravel_FuncBobbing` (be_ai_move.c:2438-2483).
    pub fn finish_travel_func_bobbing(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let (_bob_start, bob_end, bob_origin) = self.func_bob_start_end(reach);
        let dir = sub(bob_origin, bob_end);
        let mut dist = length(dir);
        if dist < 16.0 {
            let mut hordir = sub(reach.end, ms.origin);
            if ms.moveflags & MFL_SWIMMING == 0 {
                hordir[2] = 0.0;
            }
            dist = normalize(&mut hordir);
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            // QUIRK (C bug, preserved): moves along `dir` (bob
            // origin minus bob end, unnormalized), not `hordir`
            // (be_ai_move.c:2460-2461).
            if speed > 5.0 {
                ea.move_(dir, speed);
            }
            result.movedir = dir;
            if ms.moveflags & MFL_SWIMMING != 0 {
                result.flags |= MOVERESULT_SWIMVIEW;
            }
        } else {
            let bottomcenter = self.mover_bottom_center(reach);
            let mut hordir = sub(bottomcenter, ms.origin);
            if ms.moveflags & MFL_SWIMMING == 0 {
                hordir[2] = 0.0;
            }
            dist = normalize(&mut hordir);
            if dist > 5.0 {
                if dist > 100.0 {
                    dist = 100.0;
                }
                let speed = 400.0 - (400.0 - 4.0 * dist);
                ea.move_(hordir, speed);
                result.movedir = hordir;
            }
        }
        result
    }

    /// `GrappleState` (be_ai_move.c:2492-2513): 0 no grapple,
    /// 1 hook flying, 2 pulling.
    pub fn grapple_state(&self, ms: &MoveState, _reach: &Reachability) -> i32 {
        if ms.moveflags & MFL_GRAPPLEPULL != 0 {
            return 2;
        }
        let mut ent = self.world.next_entity(0);
        // C trusts the iteration; the cap only bites a cycling world.
        for _ in 0..100_000 {
            if ent == 0 {
                break;
            }
            if self.world.entity_type(ent) == self.libvars.entitytypemissile as i32
                && self.world.entity_weapon(ent) == self.libvars.weapindex_grapple as i32
            {
                return 1;
            }
            ent = self.world.next_entity(ent);
        }
        0
    }

    /// `BotResetGrapple` (be_ai_move.c:2522-2540): drop the grapple
    /// when the last reachability is not a grapple reachability.
    pub fn reset_grapple(&mut self, ms: &mut MoveState, ea: &ElementaryActions) {
        let reach = reachability_from_num(self.aas, ms.lastreachnum);
        if reach.traveltype & TRAVELTYPE_MASK != TRAVEL_GRAPPLEHOOK
            && (ms.moveflags & MFL_ACTIVEGRAPPLE != 0 || ms.grapplevisible_time != 0.0)
        {
            if self.libvars.offhandgrapple != 0.0 {
                self.commands
                    .push(ea.command(&self.libvars.cmd_grappleoff.clone()));
            }
            ms.moveflags &= !MFL_ACTIVEGRAPPLE;
            ms.grapplevisible_time = 0.0;
        }
    }

    /// `BotTravel_Grapple` (be_ai_move.c:2548-2692).
    pub fn travel_grapple(
        &mut self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if ms.moveflags & MFL_GRAPPLERESET != 0 {
            if self.libvars.offhandgrapple != 0.0 {
                self.commands
                    .push(ea.command(&self.libvars.cmd_grappleoff.clone()));
            }
            ms.moveflags &= !MFL_ACTIVEGRAPPLE;
            // QUIRK: MFL_GRAPPLERESET itself stays set; it is
            // cleared when a new reachability is chosen
            // (be_ai_move.c:3272).
            return result;
        }
        if self.libvars.offhandgrapple as i32 == 0 {
            result.weapon = self.libvars.weapindex_grapple as i32;
            result.flags |= MOVERESULT_MOVEMENTWEAPON;
        }
        if ms.moveflags & MFL_ACTIVEGRAPPLE != 0 {
            let state = self.grapple_state(ms, reach);
            let mut dir = sub(reach.end, ms.origin);
            dir[2] = 0.0;
            let dist = length(dir);
            if state != 0 && dist < 48.0 {
                if ms.lastgrappledist - dist < 1.0 {
                    // Arrived: release and end the reachability.
                    if self.libvars.offhandgrapple != 0.0 {
                        self.commands
                            .push(ea.command(&self.libvars.cmd_grappleoff.clone()));
                    }
                    ms.moveflags &= !MFL_ACTIVEGRAPPLE;
                    ms.moveflags |= MFL_GRAPPLERESET;
                    ms.reachability_time = 0.0;
                    return result;
                }
            } else if state == 0 || (state == 2 && dist > ms.lastgrappledist - 2.0) {
                if ms.grapplevisible_time < self.now - 0.4 {
                    // Grapple lost: release and end the reachability.
                    if self.libvars.offhandgrapple != 0.0 {
                        self.commands
                            .push(ea.command(&self.libvars.cmd_grappleoff.clone()));
                    }
                    ms.moveflags &= !MFL_ACTIVEGRAPPLE;
                    ms.moveflags |= MFL_GRAPPLERESET;
                    ms.reachability_time = 0.0;
                    return result;
                }
            } else {
                ms.grapplevisible_time = self.now;
            }
            if self.libvars.offhandgrapple as i32 == 0 {
                ea.attack();
            }
            ms.lastgrappledist = dist;
        } else {
            ms.grapplevisible_time = self.now;
            let mut dir = sub(reach.start, ms.origin);
            if ms.moveflags & MFL_SWIMMING == 0 {
                dir[2] = 0.0;
            }
            let org = [
                ms.origin[0] + ms.viewoffset[0],
                ms.origin[1] + ms.viewoffset[1],
                ms.origin[2] + ms.viewoffset[2],
            ];
            let viewdir = sub(reach.end, org);
            let dist = normalize(&mut dir);
            result.ideal_viewangles = vector2angles(viewdir);
            result.flags |= MOVERESULT_MOVEMENTVIEW;
            if dist < 5.0
                && angle_diff(result.ideal_viewangles[0], ms.viewangles[0]).abs() < 2.0
                && angle_diff(result.ideal_viewangles[1], ms.viewangles[1]).abs() < 2.0
            {
                // Fire only with a clear hook path.
                let trace = self.world.trace_bsp_ent(
                    org,
                    None,
                    None,
                    reach.end,
                    ms.entitynum,
                    CONTENTS_SOLID,
                );
                if length(sub(reach.end, trace.endpos)) > 16.0 {
                    result.failure = true;
                    return result;
                }
                if self.libvars.offhandgrapple != 0.0 {
                    self.commands
                        .push(ea.command(&self.libvars.cmd_grappleon.clone()));
                } else {
                    ea.attack();
                }
                ms.moveflags |= MFL_ACTIVEGRAPPLE;
                ms.lastgrappledist = 999999.0;
            } else {
                let speed = if dist < 70.0 {
                    300.0 - (300.0 - 4.0 * dist)
                } else {
                    400.0
                };
                self.check_blocked(ms, dir, true, &mut result);
                ea.move_(dir, speed);
                result.movedir = dir;
            }
            // Wandered into another area before grappling: drop
            // the reachability.
            let areanum = self.world.point_area_num(ms.origin);
            if areanum != 0 && areanum != ms.reachareanum {
                ms.reachability_time = 0.0;
            }
        }
        result
    }

    /// `BotTravel_RocketJump` (be_ai_move.c:2701-2756).
    pub fn travel_rocket_jump(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        self.travel_weapon_jump(ms, ea, reach, self.libvars.weapindex_rocketlauncher, true)
    }

    /// `BotTravel_BFGJump` (be_ai_move.c:2765-2816).
    pub fn travel_bfg_jump(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        self.travel_weapon_jump(ms, ea, reach, self.libvars.weapindex_bfg10k, false)
    }

    fn travel_weapon_jump(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
        weapindex: f32,
        aim_first: bool,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut hordir = [
            reach.start[0] - ms.origin[0],
            reach.start[1] - ms.origin[1],
            0.0,
        ];
        let mut dist = normalize(&mut hordir);
        if aim_first {
            // Rocket jump aims before the fire check
            // (be_ai_move.c:2713-2716).
            result.ideal_viewangles = vector2angles(hordir);
            result.ideal_viewangles[0] = 90.0; // PITCH: straight down
        }
        // QUIRK (C bug, preserved): BFG jump checks the view against
        // the still-zeroed ideal_viewangles (be_ai_move.c:2780-2782
        // vs rocket's 2713-2716), so it fires only when the bot
        // already looks near [0, 0] instead of straight down.
        if dist < 5.0
            && angle_diff(result.ideal_viewangles[0], ms.viewangles[0]).abs() < 5.0
            && angle_diff(result.ideal_viewangles[1], ms.viewangles[1]).abs() < 5.0
        {
            hordir = [
                reach.end[0] - ms.origin[0],
                reach.end[1] - ms.origin[1],
                0.0,
            ];
            normalize(&mut hordir);
            ea.jump();
            ea.attack();
            ea.move_(hordir, 800.0);
            ms.jumpreach = ms.lastreachnum;
        } else {
            if dist > 80.0 {
                dist = 80.0;
            }
            let speed = 400.0 - (400.0 - 5.0 * dist);
            ea.move_(hordir, speed);
        }
        result.ideal_viewangles = vector2angles(hordir);
        result.ideal_viewangles[0] = 90.0;
        ea.view(result.ideal_viewangles);
        result.flags |= MOVERESULT_MOVEMENTVIEWSET;
        ea.select_weapon(weapindex as i32);
        result.weapon = weapindex as i32;
        result.flags |= MOVERESULT_MOVEMENTWEAPON;
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_WeaponJump` (be_ai_move.c:2825-2855).
    pub fn finish_travel_weapon_jump(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        if ms.jumpreach == 0 {
            return result;
        }
        let (possible, mut hordir, mut speed) =
            air_control(&self.libvars.sv, ms.origin, ms.velocity, reach.end);
        if !possible {
            hordir = sub(reach.end, ms.origin);
            hordir[2] = 0.0;
            normalize(&mut hordir);
            speed = 400.0;
        }
        ea.move_(hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_JumpPad` (be_ai_move.c:2864-2879): move toward
    /// the pad start with the unnormalized direction (M2
    /// [`jumppad_travel_direction`]).
    pub fn travel_jump_pad(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let hordir = jumppad_travel_direction(reach.start, ms.origin);
        self.check_blocked(ms, hordir, true, &mut result);
        ea.move_(hordir, 400.0);
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_JumpPad` (be_ai_move.c:2887-2906).
    pub fn finish_travel_jump_pad(
        &self,
        ms: &MoveState,
        ea: &mut ElementaryActions,
        reach: &Reachability,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let (possible, mut hordir, mut speed) =
            air_control(&self.libvars.sv, ms.origin, ms.velocity, reach.end);
        if !possible {
            hordir = [
                reach.end[0] - ms.origin[0],
                reach.end[1] - ms.origin[1],
                0.0,
            ];
            normalize(&mut hordir);
            speed = 400.0;
        }
        self.check_blocked(ms, hordir, true, &mut result);
        ea.move_(hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotMoveInGoalArea` (be_ai_move.c:2947-2994): walk/swim
    /// straight at the goal origin.
    pub fn move_in_goal_area(
        &self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        goal: &MoveGoal,
    ) -> MoveResult {
        let mut result = MoveResult::default();
        let mut dir = [
            goal.origin[0] - ms.origin[0],
            goal.origin[1] - ms.origin[1],
            0.0,
        ];
        if ms.moveflags & MFL_SWIMMING != 0 {
            dir[2] = goal.origin[2] - ms.origin[2];
            result.traveltype = TRAVEL_SWIM;
        } else {
            result.traveltype = TRAVEL_WALK;
        }
        let mut dist = normalize(&mut dir);
        if dist > 100.0 {
            dist = 100.0;
        }
        let mut speed = 400.0 - (400.0 - 4.0 * dist);
        if speed < 10.0 {
            speed = 0.0;
        }
        self.check_blocked(ms, dir, true, &mut result);
        ea.move_(dir, speed);
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.ideal_viewangles = vector2angles(dir);
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        ms.lastreachnum = 0;
        ms.lastareanum = 0;
        ms.lastgoalareanum = goal.areanum;
        ms.lastorigin = ms.origin;
        result
    }
}

// ---------------------------------------------------------------------------
// BotMoveToGoal dispatch (be_ai_move.c:3003-3456)
// ---------------------------------------------------------------------------

impl<'a, 'r, 'w, W: MoveWorld, R: FnMut() -> f32> MoveAi<'a, 'r, 'w, W, R> {
    /// `BotMoveToGoal` (be_ai_move.c:3003-3456): move `ms` toward
    /// `goal` under `travelflags`, emitting elementary actions into
    /// `ea` and the outcome into `result`.
    ///
    /// `result` is an out-parameter like C's because the prologue
    /// resets only failure/type/blocked/blockentity/traveltype/
    /// flags (be_ai_move.c:3013-3018): on the no-goal, blocked-on-
    /// entity and airborne crouch/teleport paths, `weapon`,
    /// `movedir` and `ideal_viewangles` keep the caller's previous
    /// values. Executor results replace the whole struct, which
    /// also wipes the `MOVERESULT_ONTOPOF_ELEVATOR/FUNCBOB` flags
    /// set earlier in the same call (QUIRK, be_ai_move.c:3096,3119
    /// vs 3341).
    pub fn move_to_goal(
        &mut self,
        ms: &mut MoveState,
        ea: &mut ElementaryActions,
        goal: Option<&MoveGoal>,
        travelflags: i32,
        result: &mut MoveResult,
    ) {
        result.failure = false;
        result.result_type = 0;
        result.blocked = false;
        result.blockentity = 0;
        result.traveltype = 0;
        result.flags = 0;

        // Reset the grapple before the goal test: the bot could
        // lose all goals while stuck to a wall.
        self.reset_grapple(ms, ea);
        let Some(goal) = goal else {
            result.failure = true;
            return;
        };
        ms.moveflags &= !(MFL_SWIMMING | MFL_AGAINSTLADDER);
        if on_ground(
            self.world,
            &self.phys,
            ms.origin,
            ms.presencetype,
            ms.entitynum,
        ) {
            ms.moveflags |= MFL_ONGROUND;
        }
        if ms.moveflags & MFL_ONGROUND != 0 {
            let ent = self.on_top_of_entity(ms);
            if ent != -1 {
                let modelnum = self.world.entity_modelindex(ent);
                if (0..MAX_MODELS as i32).contains(&modelnum) {
                    match self.model_type(modelnum) {
                        MODELTYPE_FUNC_PLAT | MODELTYPE_FUNC_BOB => {
                            let (travel, ontop_flag) =
                                if self.model_type(modelnum) == MODELTYPE_FUNC_PLAT {
                                    (TRAVEL_ELEVATOR, MOVERESULT_ONTOPOF_ELEVATOR)
                                } else {
                                    (TRAVEL_FUNCBOB, MOVERESULT_ONTOPOF_FUNCBOB)
                                };
                            let reach = reachability_from_num(self.aas, ms.lastreachnum);
                            if reach.traveltype & TRAVELTYPE_MASK != travel
                                || reach.facenum & 0x0000_ffff != modelnum
                            {
                                // Accidentally ended up on the mover:
                                // adopt its reachability.
                                let reachnum = next_model_reachability(self.aas, 0, modelnum);
                                if reachnum != 0 {
                                    let reach = reachability_from_num(self.aas, reachnum);
                                    ms.lastreachnum = reachnum;
                                    ms.reachability_time =
                                        self.now + reachability_time(&reach) as f32;
                                } else {
                                    result.blocked = true;
                                    result.blockentity = ent;
                                    result.flags |= MOVERESULT_ONTOPOFOBSTACLE;
                                    return;
                                }
                            }
                            result.flags |= ontop_flag;
                        }
                        MODELTYPE_FUNC_STATIC | MODELTYPE_FUNC_DOOR => {
                            ms.areanum = self.fuzzy_point_reachability_area(ms.origin);
                            if self.area_reachability(ms.areanum) == 0 {
                                result.blocked = true;
                                result.blockentity = ent;
                                result.flags |= MOVERESULT_ONTOPOFOBSTACLE;
                                return;
                            }
                        }
                        _ => {
                            result.blocked = true;
                            result.blockentity = ent;
                            result.flags |= MOVERESULT_ONTOPOFOBSTACLE;
                            return;
                        }
                    }
                }
            }
        }
        if swimming(self.world, ms.origin) {
            ms.moveflags |= MFL_SWIMMING;
        }
        if against_ladder(self.world, ms.origin) {
            ms.moveflags |= MFL_AGAINSTLADDER;
        }

        if ms.moveflags & (MFL_ONGROUND | MFL_SWIMMING | MFL_AGAINSTLADDER) != 0 {
            ms.areanum = self.fuzzy_point_reachability_area(ms.origin);
            if ms.areanum == 0 {
                result.failure = true;
                result.blocked = true;
                result.blockentity = 0;
                result.result_type = RESULTTYPE_INSOLIDAREA;
                return;
            }
            if ms.areanum == goal.areanum {
                *result = self.move_in_goal_area(ms, ea, goal);
                return;
            }
            // Reuse last think's reachability while it stays valid.
            let mut reachnum = ms.lastreachnum;
            if reachnum != 0 {
                let reach = reachability_from_num(self.aas, reachnum);
                if travel_flag_for_type(reach.traveltype) & travelflags == 0 {
                    reachnum = 0;
                } else if reach.traveltype & TRAVELTYPE_MASK == TRAVEL_GRAPPLEHOOK {
                    if ms.reachability_time < self.now || ms.moveflags & MFL_GRAPPLERESET != 0 {
                        reachnum = 0;
                    }
                } else if matches!(
                    reach.traveltype & TRAVELTYPE_MASK,
                    TRAVEL_ELEVATOR | TRAVEL_FUNCBOB
                ) {
                    if result.flags & (MOVERESULT_ONTOPOF_ELEVATOR | MOVERESULT_ONTOPOF_FUNCBOB)
                        != 0
                    {
                        ms.reachability_time = self.now + 5.0;
                    }
                    if ms.areanum == reach.areanum || ms.reachability_time < self.now {
                        reachnum = 0;
                    }
                } else if ms.lastgoalareanum != goal.areanum
                    || ms.reachability_time < self.now
                    || ms.lastareanum != ms.areanum
                {
                    reachnum = 0;
                }
            }
            let mut resultflags = 0;
            if reachnum == 0 {
                let avoidspots: Vec<AvoidSpot> = ms.avoidspots[..ms.numavoidspots].to_vec();
                reachnum = self.get_reachability_to_goal(
                    ms.origin,
                    ms.areanum,
                    ms.lastgoalareanum,
                    ms.lastareanum,
                    &ms.avoidreach,
                    &ms.avoidreachtimes,
                    &ms.avoidreachtries,
                    goal,
                    travelflags,
                    &avoidspots,
                    Some(&mut resultflags),
                );
                ms.reachareanum = ms.areanum;
                ms.jumpreach = 0;
                ms.moveflags &= !MFL_GRAPPLERESET;
                if reachnum != 0 {
                    let reach = reachability_from_num(self.aas, reachnum);
                    ms.reachability_time = self.now + reachability_time(&reach) as f32;
                    self.add_to_avoid_reach(ms, reachnum, AVOIDREACH_TIME);
                }
            }
            ms.lastreachnum = reachnum;
            ms.lastgoalareanum = goal.areanum;
            ms.lastareanum = ms.areanum;
            if reachnum != 0 {
                let reach = reachability_from_num(self.aas, reachnum);
                result.traveltype = reach.traveltype;
                // Unknown travel types print PRT_FATAL in C and
                // leave the prologue result (traveltype re-set
                // below); same here, minus the print.
                let executed = match reach.traveltype & TRAVELTYPE_MASK {
                    TRAVEL_WALK => Some(self.travel_walk(ms, ea, &reach)),
                    TRAVEL_CROUCH => Some(self.travel_crouch(ms, ea, &reach)),
                    TRAVEL_BARRIERJUMP => Some(self.travel_barrier_jump(ms, ea, &reach)),
                    TRAVEL_LADDER => Some(self.travel_ladder(ms, ea, &reach)),
                    TRAVEL_WALKOFFLEDGE => Some(self.travel_walk_off_ledge(ms, ea, &reach)),
                    TRAVEL_JUMP => Some(self.travel_jump(ms, ea, &reach)),
                    TRAVEL_SWIM => Some(self.travel_swim(ms, ea, &reach)),
                    TRAVEL_WATERJUMP => Some(self.travel_water_jump(ms, ea, &reach)),
                    TRAVEL_TELEPORT => Some(self.travel_teleport(ms, ea, &reach)),
                    TRAVEL_ELEVATOR => Some(self.travel_elevator(ms, ea, &reach)),
                    TRAVEL_GRAPPLEHOOK => Some(self.travel_grapple(ms, ea, &reach)),
                    TRAVEL_ROCKETJUMP => Some(self.travel_rocket_jump(ms, ea, &reach)),
                    TRAVEL_BFGJUMP => Some(self.travel_bfg_jump(ms, ea, &reach)),
                    TRAVEL_JUMPPAD => Some(self.travel_jump_pad(ms, ea, &reach)),
                    TRAVEL_FUNCBOB => Some(self.travel_func_bobbing(ms, ea, &reach)),
                    _ => None,
                };
                if let Some(executed) = executed {
                    *result = executed;
                }
                result.traveltype = reach.traveltype;
                result.flags |= resultflags;
            } else {
                result.failure = true;
                result.flags |= resultflags;
            }
        } else {
            // Airborne: first check whether a jumppad was used
            // unknowingly, tracing back along the velocity.
            let end = [
                ms.origin[0] - 2.0 * ms.thinktime * ms.velocity[0],
                ms.origin[1] - 2.0 * ms.thinktime * ms.velocity[1],
                ms.origin[2] - 2.0 * ms.thinktime * ms.velocity[2],
            ];
            let areas = self.world.trace_areas(ms.origin, end, 16);
            for (area, _point) in areas.iter().rev() {
                let area = *area;
                let jumppad = self
                    .aas
                    .settings(area)
                    .is_some_and(|settings| settings.contents & AREACONTENTS_JUMPPAD != 0);
                if !jumppad {
                    continue;
                }
                let avoidspots: Vec<AvoidSpot> = ms.avoidspots[..ms.numavoidspots].to_vec();
                let mut lastreachnum = self.get_reachability_to_goal(
                    end,
                    area,
                    ms.lastgoalareanum,
                    ms.lastareanum,
                    &ms.avoidreach,
                    &ms.avoidreachtimes,
                    &ms.avoidreachtries,
                    goal,
                    TFL_JUMPPAD,
                    &avoidspots,
                    None,
                );
                if lastreachnum != 0 {
                    ms.lastreachnum = lastreachnum;
                    ms.lastareanum = area;
                    break;
                }
                // Fall back to any jumppad reachability of the area.
                lastreachnum = next_area_reachability(self.aas, area, 0);
                while lastreachnum != 0 {
                    let reach = reachability_from_num(self.aas, lastreachnum);
                    if reach.traveltype & TRAVELTYPE_MASK == TRAVEL_JUMPPAD {
                        ms.lastreachnum = lastreachnum;
                        ms.lastareanum = area;
                    }
                    lastreachnum = next_area_reachability(self.aas, area, lastreachnum);
                }
                // QUIRK (C bug, preserved): `lastreachnum` is 0
                // after the loop, so this break never fires and
                // earlier traced areas keep overwriting
                // ms.lastreachnum (be_ai_move.c:3391).
                if lastreachnum != 0 {
                    break;
                }
            }
            if ms.lastreachnum != 0 {
                let reach = reachability_from_num(self.aas, ms.lastreachnum);
                result.traveltype = reach.traveltype;
                // Crouch/teleport finish do nothing, keeping the
                // prologue result (and caller's stale fields).
                let executed = match reach.traveltype & TRAVELTYPE_MASK {
                    TRAVEL_WALK => Some(self.travel_walk(ms, ea, &reach)),
                    TRAVEL_CROUCH | TRAVEL_TELEPORT => None,
                    TRAVEL_BARRIERJUMP => Some(self.finish_travel_barrier_jump(ms, ea, &reach)),
                    TRAVEL_LADDER => Some(self.travel_ladder(ms, ea, &reach)),
                    TRAVEL_WALKOFFLEDGE => Some(self.finish_travel_walk_off_ledge(ms, ea, &reach)),
                    TRAVEL_JUMP => Some(self.finish_travel_jump(ms, ea, &reach)),
                    TRAVEL_SWIM => Some(self.travel_swim(ms, ea, &reach)),
                    TRAVEL_WATERJUMP => Some(self.finish_travel_water_jump(ms, ea, &reach)),
                    TRAVEL_ELEVATOR => Some(self.finish_travel_elevator(ms, ea, &reach)),
                    TRAVEL_GRAPPLEHOOK => Some(self.travel_grapple(ms, ea, &reach)),
                    TRAVEL_ROCKETJUMP | TRAVEL_BFGJUMP => {
                        Some(self.finish_travel_weapon_jump(ms, ea, &reach))
                    }
                    TRAVEL_JUMPPAD => Some(self.finish_travel_jump_pad(ms, ea, &reach)),
                    TRAVEL_FUNCBOB => Some(self.finish_travel_func_bobbing(ms, ea, &reach)),
                    _ => None,
                };
                if let Some(executed) = executed {
                    *result = executed;
                }
                result.traveltype = reach.traveltype;
            }
        }
        if result.blocked {
            ms.reachability_time -= 10.0 * ms.thinktime;
        }
        ms.lastorigin = ms.origin;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aas::{AREA_GROUNDED, Area, AreaSettings, Cluster, Portal, TRAVEL_INVALID};
    use crate::ea::{
        ACTION_ATTACK, ACTION_CROUCH, ACTION_JUMP, ACTION_MOVEFORWARD, ACTION_MOVEUP, ACTION_WALK,
    };
    use crate::movement::{AasTrace, BspTrace, LadderFace};
    use crate::route::TFL_DEFAULT;
    use alloc::collections::VecDeque;
    use alloc::vec;
    use core::cell::RefCell;

    /// Flat floor at origin height 24, scripted traces/entities.
    struct FakeWorld {
        contents: i32,
        area_num: i32,
        area_presence: i32,
        trace_areas_result: Vec<(i32, Vec3)>,
        scripted_client: RefCell<VecDeque<AasTrace>>,
        scripted_ent: RefCell<VecDeque<EntTrace>>,
        // (ent, type, weapon, modelindex, modelnum)
        entities: Vec<(i32, i32, i32, i32, i32)>,
        mover_origin: Option<Vec3>,
        bsp_mins: Vec3,
        bsp_maxs: Vec3,
        bsp_origin: Vec3,
        // (ent, classname, model)
        bsp_entities: Vec<(i32, &'static str, &'static str)>,
    }

    impl FakeWorld {
        fn flat() -> Self {
            Self {
                contents: 0,
                area_num: 1,
                area_presence: PRESENCE_NORMAL,
                trace_areas_result: Vec::new(),
                scripted_client: RefCell::new(VecDeque::new()),
                scripted_ent: RefCell::new(VecDeque::new()),
                entities: Vec::new(),
                mover_origin: None,
                bsp_mins: [-32.0, -32.0, -8.0],
                bsp_maxs: [32.0, 32.0, 8.0],
                bsp_origin: [0.0; 3],
                bsp_entities: Vec::new(),
            }
        }
        fn script_ent(&self, traces: Vec<EntTrace>) {
            *self.scripted_ent.borrow_mut() = traces.into();
        }
        fn entity(&self, ent: i32) -> Option<&(i32, i32, i32, i32, i32)> {
            self.entities.iter().find(|e| e.0 == ent)
        }
    }

    impl MovementWorld for FakeWorld {
        fn trace_client_bbox(
            &self,
            start: Vec3,
            end: Vec3,
            _presencetype: i32,
            _passent: i32,
        ) -> AasTrace {
            if let Some(trace) = self.scripted_client.borrow_mut().pop_front() {
                return trace;
            }
            let floor_z = 24.0;
            if start[2] >= floor_z && end[2] < floor_z {
                let fraction = (start[2] - floor_z) / (start[2] - end[2]);
                AasTrace {
                    startsolid: false,
                    fraction,
                    endpos: [
                        start[0] + (end[0] - start[0]) * fraction,
                        start[1] + (end[1] - start[1]) * fraction,
                        floor_z,
                    ],
                    ent: 0,
                    lastarea: 1,
                    area: 1,
                    planenum: 1,
                }
            } else {
                AasTrace {
                    startsolid: false,
                    fraction: 1.0,
                    endpos: end,
                    ent: 0,
                    lastarea: 1,
                    area: 0,
                    planenum: 0,
                }
            }
        }
        fn trace_bsp(
            &self,
            _start: Vec3,
            _mins: Option<Vec3>,
            _maxs: Option<Vec3>,
            end: Vec3,
            _passent: i32,
            _contents: i32,
        ) -> BspTrace {
            BspTrace {
                startsolid: false,
                fraction: 1.0,
                endpos: end,
            }
        }
        fn point_contents(&self, _point: Vec3) -> i32 {
            self.contents
        }
        fn point_area_num(&self, _point: Vec3) -> i32 {
            self.area_num
        }
        fn area_contents(&self, _areanum: i32) -> i32 {
            0
        }
        fn area_flags(&self, _areanum: i32) -> i32 {
            0
        }
        fn area_presence_type(&self, _areanum: i32) -> i32 {
            self.area_presence
        }
        fn plane_normal(&self, _planenum: i32) -> Vec3 {
            [0.0, 0.0, 1.0]
        }
        fn trace_areas(&self, _start: Vec3, _end: Vec3, _maxareas: i32) -> Vec<(i32, Vec3)> {
            self.trace_areas_result.clone()
        }
        fn ladder_faces(&self, _areanum: i32, _origin: Vec3) -> Vec<LadderFace> {
            Vec::new()
        }
    }

    impl MoveWorld for FakeWorld {
        fn trace_bsp_ent(
            &self,
            _start: Vec3,
            _mins: Option<Vec3>,
            _maxs: Option<Vec3>,
            end: Vec3,
            _passent: i32,
            _contents: i32,
        ) -> EntTrace {
            if let Some(trace) = self.scripted_ent.borrow_mut().pop_front() {
                return trace;
            }
            EntTrace {
                endpos: end,
                ..EntTrace::default()
            }
        }
        fn entity_modelindex(&self, entnum: i32) -> i32 {
            self.entity(entnum).map_or(0, |e| e.3)
        }
        fn entity_model_num(&self, entnum: i32) -> i32 {
            self.entity(entnum).map_or(0, |e| e.4)
        }
        fn next_entity(&self, entnum: i32) -> i32 {
            self.entities
                .iter()
                .map(|e| e.0)
                .filter(|&ent| ent > entnum)
                .min()
                .unwrap_or(0)
        }
        fn entity_type(&self, entnum: i32) -> i32 {
            self.entity(entnum).map_or(0, |e| e.1)
        }
        fn entity_weapon(&self, entnum: i32) -> i32 {
            self.entity(entnum).map_or(0, |e| e.2)
        }
        fn bsp_model_mins_maxs_origin(&self, _modelnum: i32, _angles: Vec3) -> (Vec3, Vec3, Vec3) {
            (self.bsp_mins, self.bsp_maxs, self.bsp_origin)
        }
        fn origin_of_mover_with_model_num(&self, _modelnum: i32) -> Option<Vec3> {
            self.mover_origin
        }
        fn next_bsp_entity(&self, ent: i32) -> i32 {
            self.bsp_entities
                .iter()
                .map(|e| e.0)
                .filter(|&e| e > ent)
                .min()
                .unwrap_or(0)
        }
        fn bsp_epair(&self, ent: i32, key: &str) -> Option<String> {
            self.bsp_entities.iter().find(|e| e.0 == ent).and_then(|e| {
                if key == "classname" {
                    Some(String::from(e.1))
                } else if key == "model" {
                    Some(String::from(e.2))
                } else {
                    None
                }
            })
        }
    }

    fn settings(
        clusterareanum: i32,
        numreachableareas: i32,
        firstreachablearea: i32,
    ) -> AreaSettings {
        AreaSettings {
            contents: 0,
            areaflags: AREA_GROUNDED,
            presencetype: PRESENCE_NORMAL,
            cluster: 1,
            clusterareanum,
            numreachableareas,
            firstreachablearea,
        }
    }

    fn reach(areanum: i32, start: Vec3, end: Vec3, traveltype: i32) -> Reachability {
        Reachability {
            areanum,
            facenum: 0,
            edgenum: 0,
            start,
            end,
            traveltype,
            traveltime: 100,
        }
    }

    /// Areas 1 <-> 2 in one cluster; reach 1 walks 1->2.
    fn two_area_aas(traveltype: i32) -> Aas {
        Aas {
            areas: (0..3)
                .map(|areanum| Area {
                    areanum,
                    ..Area::default()
                })
                .collect(),
            area_settings: vec![
                AreaSettings::default(),
                settings(0, 1, 1),
                settings(1, 1, 2),
            ],
            reachability: vec![
                Reachability::default(),
                reach(2, [40.0, 0.0, 24.0], [60.0, 0.0, 24.0], traveltype),
                reach(1, [60.0, 0.0, 24.0], [40.0, 0.0, 24.0], TRAVEL_WALK),
            ],
            portals: vec![Portal::default()],
            clusters: vec![
                Cluster::default(),
                Cluster {
                    numareas: 2,
                    numreachabilityareas: 2,
                    numportals: 0,
                    firstportal: 0,
                },
            ],
            ..Aas::default()
        }
    }

    fn make_ai<'a, 'r, 'w>(
        world: &'w FakeWorld,
        aas: &'a Aas,
        router: &'r mut Router<'a>,
        draws: Vec<f32>,
    ) -> MoveAi<'a, 'r, 'w, FakeWorld, impl FnMut() -> f32 + use<>> {
        let mut draws = draws.into_iter();
        MoveAi::new(world, aas, router, move || draws.next().unwrap_or(0.5))
    }

    fn bot(origin: Vec3) -> MoveState {
        MoveState {
            origin,
            entitynum: 1,
            thinktime: 0.1,
            presencetype: PRESENCE_NORMAL,
            areanum: 1,
            reachareanum: 1,
            ..MoveState::default()
        }
    }

    #[test]
    fn state_init_reset_avoid_and_pool() {
        let mut ms = MoveState {
            moveflags: MFL_BARRIERJUMP | MFL_ONGROUND,
            ..MoveState::default()
        };
        ms.init(&InitMove {
            origin: [1.0, 2.0, 3.0],
            velocity: [4.0, 5.0, 6.0],
            entitynum: 7,
            client: 6,
            thinktime: 0.05,
            presencetype: PRESENCE_CROUCH,
            or_moveflags: MFL_WALK | MFL_GRAPPLEPULL,
            ..InitMove::default()
        });
        assert_eq!(ms.origin, [1.0, 2.0, 3.0]);
        // Player-state flags synced, barrier jump persists.
        assert_eq!(ms.moveflags, MFL_BARRIERJUMP | MFL_WALK | MFL_GRAPPLEPULL);
        ms.add_avoid_spot([0.0; 3], 10.0, AVOID_ALWAYS);
        ms.add_avoid_spot([1.0; 3], 10.0, AVOID_DONTBLOCK);
        assert_eq!(ms.numavoidspots, 2);
        ms.add_avoid_spot([0.0; 3], 0.0, AVOID_CLEAR);
        assert_eq!(ms.numavoidspots, 0);
        for _ in 0..40 {
            ms.add_avoid_spot([0.0; 3], 1.0, AVOID_ALWAYS);
        }
        assert_eq!(ms.numavoidspots, MAX_AVOIDSPOTS);
        ms.avoidreach[0] = 9;
        ms.avoidreachtimes[0] = 12.0;
        ms.avoidreachtries[0] = 3;
        ms.reset_last_avoid_reach();
        assert_eq!(ms.avoidreachtimes[0], 0.0);
        assert_eq!(ms.avoidreachtries[0], 2);
        ms.reset();
        assert_eq!(ms, MoveState::default());

        let mut pool = MoveStatePool::new();
        assert_eq!(pool.alloc(), 1);
        assert_eq!(pool.alloc(), 2);
        assert!(pool.free(1));
        assert_eq!(pool.alloc(), 1);
        assert!(!pool.free(0));
        assert!(!pool.free(99));
        assert!(pool.get(2).is_some());
        assert!(pool.get(3).is_none());
    }

    #[test]
    fn angle_and_time_helpers() {
        assert_eq!(angle_diff(350.0, 10.0), -20.0);
        assert_eq!(angle_diff(10.0, 350.0), 20.0);
        // Single wrap only.
        assert_eq!(angle_diff(720.0, 0.0), 360.0);
        assert_eq!(vector2angles([1.0, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(vector2angles([0.0, 1.0, 0.0]), [0.0, 90.0, 0.0]);
        assert_eq!(vector2angles([0.0, -1.0, 0.0]), [0.0, 270.0, 0.0]);
        assert_eq!(vector2angles([0.0, 0.0, 1.0]), [-90.0, 0.0, 0.0]);
        assert_eq!(vector2angles([0.0, 0.0, -1.0]), [-270.0, 0.0, 0.0]);
        let diag = vector2angles([1.0, 1.0, 1.0]);
        assert!((diag[1] - 45.0).abs() < 0.001);
        assert!((diag[0] + 35.264).abs() < 0.01);
        assert_eq!(
            intersection([0.0, 0.0], [10.0, 10.0], [0.0, 10.0], [10.0, 0.0]),
            Some([5.0, 5.0])
        );
        assert_eq!(
            intersection([0.0, 0.0], [10.0, 0.0], [0.0, 1.0], [10.0, 1.0]),
            None
        );
        let r = |t| reach(1, [0.0; 3], [0.0; 3], t);
        assert_eq!(reachability_time(&r(TRAVEL_WALK)), 5);
        assert_eq!(reachability_time(&r(TRAVEL_LADDER)), 6);
        assert_eq!(reachability_time(&r(TRAVEL_ELEVATOR)), 10);
        assert_eq!(reachability_time(&r(TRAVEL_GRAPPLEHOOK)), 8);
        assert_eq!(reachability_time(&r(TRAVEL_INVALID)), 8);
    }

    #[test]
    fn move_ai_math_bit_matches_pre_unification_formulas() {
        fn ref_sqrt(value: f32) -> f32 {
            if value <= 0.0 {
                return 0.0;
            }
            let mut guess = f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000);
            for _ in 0..6 {
                guess = 0.5 * (guess + value / guess);
            }
            guess
        }
        fn ref_atan_series(x: f32) -> f32 {
            let x2 = x * x;
            x * (1.0
                + x2 * (-1.0 / 3.0
                    + x2 * (0.2
                        + x2 * (-1.0 / 7.0
                            + x2 * (1.0 / 9.0 + x2 * (-1.0 / 11.0 + x2 * (1.0 / 13.0)))))))
        }
        fn ref_atan(x: f32) -> f32 {
            if x > 1.0 {
                return core::f32::consts::FRAC_PI_2 - ref_atan(1.0 / x);
            }
            if x < -1.0 {
                return -core::f32::consts::FRAC_PI_2 - ref_atan(1.0 / x);
            }
            if x > 0.41421357 {
                return core::f32::consts::FRAC_PI_4 + ref_atan_series((x - 1.0) / (x + 1.0));
            }
            if x < -0.41421357 {
                return -core::f32::consts::FRAC_PI_4 + ref_atan_series((x + 1.0) / (1.0 - x));
            }
            ref_atan_series(x)
        }
        fn ref_atan2(y: f32, x: f32) -> f32 {
            if x > 0.0 {
                ref_atan(y / x)
            } else if x < 0.0 {
                if y >= 0.0 {
                    ref_atan(y / x) + core::f32::consts::PI
                } else {
                    ref_atan(y / x) - core::f32::consts::PI
                }
            } else if y > 0.0 {
                core::f32::consts::FRAC_PI_2
            } else if y < 0.0 {
                -core::f32::consts::FRAC_PI_2
            } else {
                0.0
            }
        }
        fn ref_vector2angles(v: Vec3) -> Vec3 {
            let (yaw, pitch);
            if v[1] == 0.0 && v[0] == 0.0 {
                yaw = 0.0;
                pitch = if v[2] > 0.0 { 90.0 } else { 270.0 };
            } else {
                let mut y = if v[0] != 0.0 {
                    ref_atan2(v[1], v[0]) * 180.0 / core::f32::consts::PI
                } else if v[1] > 0.0 {
                    90.0
                } else {
                    270.0
                };
                if y < 0.0 {
                    y += 360.0;
                }
                yaw = y;
                let forward = ref_sqrt(v[0] * v[0] + v[1] * v[1]);
                let mut p = ref_atan2(v[2], forward) * 180.0 / core::f32::consts::PI;
                if p < 0.0 {
                    p += 360.0;
                }
                pitch = p;
            }
            [-pitch, yaw, 0.0]
        }

        let vals = [-320.5f32, -41.25, -1.7, -0.35, 0.0, 0.35, 1.7, 41.25, 320.5];
        for &x in &vals {
            for &y in &vals {
                for &z in &vals {
                    let v = [x, y, z];
                    let got = vector2angles(v);
                    let want = ref_vector2angles(v);
                    for axis in 0..3 {
                        assert_eq!(
                            got[axis].to_bits(),
                            want[axis].to_bits(),
                            "vector2angles({v:?})[{axis}]"
                        );
                    }
                    let mut nv = v;
                    let len = normalize(&mut nv);
                    let sq = dot(v, v);
                    let want_len = if sq != 0.0 {
                        sq * (1.0 / ref_sqrt(sq))
                    } else {
                        0.0
                    };
                    assert_eq!(len.to_bits(), want_len.to_bits(), "normalize({v:?})");
                }
            }
        }
    }

    #[test]
    fn avoid_spots_types_and_bug() {
        let walk = reach(2, [100.0, 0.0, 0.0], [200.0, 0.0, 0.0], TRAVEL_WALK);
        let spot = |x: f32, radius: f32, t: i32| AvoidSpot {
            origin: [x, 0.0, 0.0],
            radius,
            spot_type: t,
        };
        // Spot on the origin->start line.
        assert_eq!(
            avoid_spots([0.0; 3], &walk, &[spot(50.0, 10.0, AVOID_ALWAYS)]),
            AVOID_ALWAYS
        );
        // Spot on the start->end segment (checkbetween for walk).
        assert_eq!(
            avoid_spots([0.0; 3], &walk, &[spot(150.0, 10.0, AVOID_DONTBLOCK)]),
            AVOID_DONTBLOCK
        );
        // Far spot: clear.
        assert_eq!(
            avoid_spots([0.0; 3], &walk, &[spot(50.0, 10.0, AVOID_ALWAYS)]),
            AVOID_ALWAYS
        );
        assert_eq!(
            avoid_spots(
                [0.0; 3],
                &walk,
                &[AvoidSpot {
                    origin: [50.0, 100.0, 0.0],
                    radius: 10.0,
                    spot_type: AVOID_ALWAYS
                }]
            ),
            AVOID_CLEAR
        );
        // Jump (no checkbetween): spot near reach.end but far from
        // the origin->start line does NOT veto, because C discards
        // the end distance and retests the start-line distance.
        let jump = reach(2, [100.0, 0.0, 0.0], [200.0, 0.0, 0.0], TRAVEL_JUMP);
        assert_eq!(
            avoid_spots([0.0; 3], &jump, &[spot(190.0, 20.0, AVOID_ALWAYS)]),
            AVOID_CLEAR
        );
    }

    #[test]
    fn walk_crouch_barrier_swim_teleport_ladder() {
        let world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_WALK);
        let mut router = Router::new(&aas);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        let r = reach(2, [40.0, 0.0, 24.0], [60.0, 0.0, 24.0], TRAVEL_WALK);

        // Far from start: walk toward start at full speed.
        let mut ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        let result = ai.travel_walk(&mut ms, &mut ea, &r);
        assert_eq!(result.movedir, [1.0, 0.0, 0.0]);
        assert_eq!(ea.input().speed, 400.0);
        assert!(!result.blocked);

        // Within 10 of start: aim at end; MFL_WALK caps at 200.
        ms.moveflags |= MFL_WALK;
        let mut ea = ElementaryActions::new();
        ai.travel_walk(&mut ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 200.0); // MFL_WALK cap
        ms.origin = [35.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        ai.travel_walk(&mut ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 200.0);
        assert_ne!(ea.input().actionflags & ACTION_WALK, 0);

        // Crouch executor.
        let mut ea = ElementaryActions::new();
        ai.travel_crouch(&ms, &mut ea, &r);
        assert_ne!(ea.input().actionflags & ACTION_CROUCH, 0);
        assert_eq!(ea.input().speed, 400.0);

        // Barrier jump: approach speed scales, jump inside 9.
        ms.origin = [0.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        ai.travel_barrier_jump(&ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 240.0); // dist 40: 6*40
        ms.origin = [35.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        ai.travel_barrier_jump(&ms, &mut ea, &r);
        assert_ne!(ea.input().actionflags & ACTION_JUMP, 0);
        assert_eq!(ea.input().speed, 0.0); // no move action on jump think

        // Finish barrier: unnormalized dir, only when not rising fast.
        ms.velocity = [0.0, 0.0, 100.0];
        let mut ea = ElementaryActions::new();
        let result = ai.finish_travel_barrier_jump(&ms, &mut ea, &r);
        assert_eq!(result.movedir, [25.0, 0.0, 0.0]);
        ms.velocity = [0.0, 0.0, 300.0];
        let mut ea = ElementaryActions::new();
        ai.finish_travel_barrier_jump(&ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 0.0);

        // Swim aims at reach.start (quirk), swim view set.
        ms.origin = [0.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        let result = ai.travel_swim(&ms, &mut ea, &r);
        assert_eq!(result.movedir, [1.0, 0.0, 0.0]);
        assert_ne!(result.flags & MOVERESULT_SWIMVIEW, 0);

        // Teleport: slow inside 30, nothing while teleported.
        ms.origin = [20.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        ai.travel_teleport(&ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 200.0);
        ms.moveflags |= MFL_TELEPORTED;
        let mut ea = ElementaryActions::new();
        ai.travel_teleport(&ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 0.0);

        // Ladder: move forward, movement view, z-tripled view dir.
        ms.moveflags = 0;
        ms.origin = [40.0, 0.0, 24.0];
        let ladder = reach(2, [40.0, 0.0, 24.0], [40.0, 0.0, 124.0], TRAVEL_LADDER);
        let mut ea = ElementaryActions::new();
        let result = ai.travel_ladder(&ms, &mut ea, &ladder);
        assert_ne!(ea.input().actionflags & ACTION_MOVEFORWARD, 0);
        assert_ne!(result.flags & MOVERESULT_MOVEMENTVIEW, 0);
        assert_eq!(result.movedir, [0.0, 0.0, 1.0]);
        assert_eq!(result.ideal_viewangles, [-90.0, 0.0, 0.0]);
    }

    #[test]
    fn water_jump_draws() {
        let mut world = FakeWorld::flat();
        world.contents = CONTENTS_WATER;
        let aas = two_area_aas(TRAVEL_WATERJUMP);
        let mut router = Router::new(&aas);
        // crandom draws: 1.0 -> +1, then 0.5 -> 0 three times.
        let mut ai = make_ai(&world, &aas, &mut router, vec![1.0, 0.5, 0.5, 0.5]);
        let r = reach(2, [0.0, 0.0, 24.0], [30.0, 0.0, 24.0], TRAVEL_WATERJUMP);
        let ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        let result = ai.travel_water_jump(&ms, &mut ea, &r);
        assert_ne!(ea.input().actionflags & ACTION_MOVEFORWARD, 0);
        assert_ne!(ea.input().actionflags & ACTION_MOVEUP, 0); // dist 30 < 40
        // dir = [30,0,55] normalized.
        assert!((result.movedir[2] - 0.878).abs() < 0.01);
        assert_ne!(result.flags & MOVERESULT_MOVEMENTVIEW, 0);

        // Finish: unnormalized dir [30,0,70] with zero crandom.
        let mut ea = ElementaryActions::new();
        let result = ai.finish_travel_water_jump(&ms, &mut ea, &r);
        assert_eq!(ea.input().dir, [30.0, 0.0, 70.0]);
        assert_eq!(result.movedir, [30.0, 0.0, 70.0]);
    }

    #[test]
    fn walk_off_ledge_and_jump() {
        let world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_WALKOFFLEDGE);
        let mut router = Router::new(&aas);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        // Short reach (hor dist 10 < 20), close to start: speed 100.
        let r = reach(2, [40.0, 0.0, 24.0], [50.0, 0.0, 0.0], TRAVEL_WALKOFFLEDGE);
        let mut ms = bot([30.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        ai.travel_walk_off_ledge(&ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 100.0);
        // Far, short reach: speed ramps with dist (capped 64).
        ms.origin = [-100.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        ai.travel_walk_off_ledge(&ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 400.0 - (256.0 - 4.0 * 64.0));

        // Jump: at the start, jumps and sets jumpreach.
        let jump = reach(2, [100.0, 0.0, 24.0], [200.0, 0.0, 24.0], TRAVEL_JUMP);
        ms.origin = [95.0, 0.0, 24.0];
        ms.lastreachnum = 7;
        let mut ea = ElementaryActions::new();
        ai.travel_jump(&mut ms, &mut ea, &jump);
        assert_ne!(ea.input().actionflags & ACTION_JUMP, 0);
        assert_eq!(ms.jumpreach, 7);
        assert_eq!(ea.input().speed, 400.0); // 600 capped by EA_Move

        // Finish jump: nothing before jumping, air move after.
        ms.jumpreach = 0;
        let mut ea = ElementaryActions::new();
        ai.finish_travel_jump(&ms, &mut ea, &jump);
        assert_eq!(ea.input().speed, 0.0);
        ms.jumpreach = 7;
        let mut ea = ElementaryActions::new();
        ai.finish_travel_jump(&ms, &mut ea, &jump);
        assert_eq!(ea.input().speed, 400.0);
    }

    #[test]
    fn elevator_and_funcbob() {
        let mut world = FakeWorld::flat();
        world.mover_origin = Some([0.0, 0.0, 0.0]);
        world.entities = vec![(5, 0, 0, 3, 3)];
        let aas = two_area_aas(TRAVEL_ELEVATOR);
        let mut router = Router::new(&aas);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        let mut r = reach(2, [0.0, 0.0, 24.0], [60.0, 0.0, 24.0], TRAVEL_ELEVATOR);
        r.facenum = 3;

        // On the mover near the end height: move to end at 400.
        world.script_ent(vec![EntTrace {
            fraction: 0.5,
            ent: 5,
            ..EntTrace::default()
        }]);
        let mut ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        let result = ai.travel_elevator(&mut ms, &mut ea, &r);
        assert_eq!(ea.input().speed, 400.0);
        assert_eq!(result.movedir, [1.0, 0.0, 0.0]);

        // Not on it, mover up (top 108 > start 24): wait.
        drop(ai);
        world.mover_origin = Some([0.0, 0.0, 100.0]);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        ms.origin = [-100.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        let result = ai.travel_elevator(&mut ms, &mut ea, &r);
        assert_eq!(result.result_type, RESULTTYPE_ELEVATORUP);
        assert_ne!(result.flags & MOVERESULT_WAITING, 0);

        // FuncBob decoding: spawnflags 0 (z travel), packed
        // num0=-50 num1=50 in edgenum halves.
        let mut bob = reach(2, [0.0, 0.0, 24.0], [60.0, 0.0, 24.0], TRAVEL_FUNCBOB);
        bob.facenum = 3;
        bob.edgenum = ((-50i32) << 16) | 50;
        let (start, end, origin) = ai.func_bob_start_end(&bob);
        assert_eq!(start[2], -50.0);
        assert_eq!(end[2], 50.0);
        // mid is [0,0,0]; origin z accumulates, x/y set to mid.
        assert_eq!(origin, [0.0, 0.0, 100.0]);

        // Finish funcbob near end: moves along bob dir (quirk).
        drop(ai);
        world.mover_origin = Some([0.0, 0.0, 50.0]);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        ms.origin = [0.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        let result = ai.finish_travel_func_bobbing(&ms, &mut ea, &bob);
        // bob_origin [0,0,50], bob_end [0,0,50] => dir zero.
        assert_eq!(result.movedir, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn grapple_and_weapon_jumps() {
        let world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_GRAPPLEHOOK);
        let mut router = Router::new(&aas);
        let mut ai = make_ai(&world, &aas, &mut router, vec![]);
        ai.now = 10.0;
        let r = reach(2, [0.0, 0.0, 24.0], [100.0, 0.0, 124.0], TRAVEL_GRAPPLEHOOK);
        let mut ms = bot([-50.0, 0.0, 24.0]);
        ms.viewoffset = [0.0, 0.0, 26.0];

        // Inactive, far from start: approach, movement weapon set.
        let mut ea = ElementaryActions::new();
        let result = ai.travel_grapple(&mut ms, &mut ea, &r);
        assert_eq!(result.weapon, 10);
        assert_ne!(result.flags & MOVERESULT_MOVEMENTWEAPON, 0);
        assert_eq!(ea.input().speed, 200.0); // 300-(300-4*50)
        assert_eq!(ms.reachability_time, 0.0); // area 1 == reachareanum 1: untouched (was 0)

        // At start, view aligned with hook target: fire.
        ms.origin = [0.0, 0.0, 24.0];
        ms.viewangles = vector2angles([100.0, 0.0, 74.0]);
        let mut ea = ElementaryActions::new();
        ai.travel_grapple(&mut ms, &mut ea, &r);
        assert_ne!(ea.input().actionflags & ACTION_ATTACK, 0);
        assert_ne!(ms.moveflags & MFL_ACTIVEGRAPPLE, 0);
        assert_eq!(ms.lastgrappledist, 999999.0);

        // Active but hook gone and grace expired: release + reset.
        ms.grapplevisible_time = 0.0;
        let mut ea = ElementaryActions::new();
        ai.travel_grapple(&mut ms, &mut ea, &r);
        assert_eq!(ms.moveflags & MFL_ACTIVEGRAPPLE, 0);
        assert_ne!(ms.moveflags & MFL_GRAPPLERESET, 0);
        assert_eq!(ms.reachability_time, 0.0);

        // Rocket jump fires looking down; BFG quirk does not.
        let rocket = reach(2, [0.0, 0.0, 24.0], [100.0, 0.0, 24.0], TRAVEL_ROCKETJUMP);
        ms.moveflags = 0;
        ms.lastreachnum = 3;
        ms.viewangles = [90.0, 0.0, 0.0];
        let mut ea = ElementaryActions::new();
        let result = ai.travel_rocket_jump(&mut ms, &mut ea, &rocket);
        assert_ne!(ea.input().actionflags & ACTION_ATTACK, 0);
        assert_eq!(result.weapon, 5);
        assert_eq!(ea.input().viewangles[0], 90.0);
        assert_eq!(ms.jumpreach, 3);

        let mut ea = ElementaryActions::new();
        let result = ai.travel_bfg_jump(&mut ms, &mut ea, &rocket);
        assert_eq!(ea.input().actionflags & ACTION_ATTACK, 0); // zero-aim quirk
        assert_eq!(result.weapon, 9);
        ms.viewangles = [0.0, 0.0, 0.0];
        let mut ea = ElementaryActions::new();
        ai.travel_bfg_jump(&mut ms, &mut ea, &rocket);
        assert_ne!(ea.input().actionflags & ACTION_ATTACK, 0);
    }

    #[test]
    fn jumppad_and_blocked() {
        let world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_JUMPPAD);
        let mut router = Router::new(&aas);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        let r = reach(2, [40.0, 0.0, 24.0], [200.0, 0.0, 24.0], TRAVEL_JUMPPAD);
        let ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        let result = ai.travel_jump_pad(&ms, &mut ea, &r);
        // Unnormalized direction quirk.
        assert_eq!(result.movedir, [40.0, 0.0, 0.0]);
        assert_eq!(ea.input().dir, [40.0, 0.0, 0.0]);

        // Blocked by an entity ahead.
        world.script_ent(vec![EntTrace {
            fraction: 0.5,
            ent: 9,
            ..EntTrace::default()
        }]);
        let mut result = MoveResult::default();
        ai.check_blocked(&ms, [1.0, 0.0, 0.0], true, &mut result);
        assert!(result.blocked);
        assert_eq!(result.blockentity, 9);
        assert_eq!(result.flags & MOVERESULT_ONTOPOFOBSTACLE, 0);
    }

    #[test]
    fn fuzzy_reachability_and_brush_types() {
        let mut world = FakeWorld::flat();
        world.bsp_entities = vec![
            (1, "func_plat", "*3"),
            (2, "FUNC_BOBBING", "*4"),
            (3, "func_door", "*5"),
            (4, "light", "*6"),
            (5, "func_static", ""),
        ];
        let aas = two_area_aas(TRAVEL_WALK);
        let mut router = Router::new(&aas);
        let mut ai = make_ai(&world, &aas, &mut router, vec![]);
        ai.setup();
        assert_eq!(ai.modeltypes[3], MODELTYPE_FUNC_PLAT);
        assert_eq!(ai.modeltypes[4], MODELTYPE_FUNC_BOB);
        assert_eq!(ai.modeltypes[5], MODELTYPE_FUNC_DOOR);
        assert_eq!(ai.modeltypes[6], 0);
        assert_eq!(ai.modeltypes[0], MODELTYPE_FUNC_STATIC);

        // Point area has reachabilities: returned directly.
        assert_eq!(ai.fuzzy_point_reachability_area([0.0, 0.0, 24.0]), 1);
        // Standing on the world: fuzzy area.
        world.script_ent(vec![EntTrace {
            fraction: 0.5,
            ent: ENTITYNUM_WORLD,
            ..EntTrace::default()
        }]);
        assert_eq!(ai.reachability_area([0.0, 0.0, 24.0], 0), 1);
        // Standing on a plat: its reachability's destination area.
        world.entities = vec![(5, 0, 0, 3, 3)];
        let mut aas2 = two_area_aas(TRAVEL_ELEVATOR);
        aas2.reachability[1].facenum = 3;
        let mut router2 = Router::new(&aas2);
        let mut ai2 = make_ai(&world, &aas2, &mut router2, vec![]);
        ai2.setup();
        world.script_ent(vec![EntTrace {
            fraction: 0.5,
            ent: 5,
            ..EntTrace::default()
        }]);
        assert_eq!(ai2.reachability_area([0.0, 0.0, 24.0], 0), 2);
    }

    #[test]
    fn get_reachability_view_and_predict() {
        let world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_WALK);
        let mut router = Router::new(&aas);
        let mut ai = make_ai(&world, &aas, &mut router, vec![]);
        ai.now = 10.0;
        let goal = MoveGoal {
            origin: [60.0, 0.0, 24.0],
            areanum: 2,
            entitynum: 0,
        };
        let mut flags = 0;
        let reachnum = ai.get_reachability_to_goal(
            [0.0, 0.0, 24.0],
            1,
            2,
            0,
            &[0],
            &[0.0],
            &[0],
            &goal,
            TFL_DEFAULT,
            &[],
            Some(&mut flags),
        );
        assert_eq!(reachnum, 1);
        assert_eq!(flags, 0);

        // Avoided after too many tries: no reachability.
        let reachnum = ai.get_reachability_to_goal(
            [0.0, 0.0, 24.0],
            1,
            2,
            0,
            &[1],
            &[100.0],
            &[AVOIDREACH_TRIES + 1],
            &goal,
            TFL_DEFAULT,
            &[],
            None,
        );
        assert_eq!(reachnum, 0);

        // Avoid spot veto sets the result flag.
        let mut flags = 0;
        let reachnum = ai.get_reachability_to_goal(
            [0.0, 0.0, 24.0],
            1,
            2,
            0,
            &[0],
            &[0.0],
            &[0],
            &goal,
            TFL_DEFAULT,
            &[AvoidSpot {
                origin: [20.0, 0.0, 24.0],
                radius: 10.0,
                spot_type: AVOID_ALWAYS,
            }],
            Some(&mut flags),
        );
        assert_eq!(reachnum, 0);
        assert_ne!(flags & MOVERESULT_BLOCKEDBYAVOIDSPOT, 0);

        // View target 30 units along origin->start->end->goal.
        let mut ms = bot([0.0, 0.0, 24.0]);
        ms.lastreachnum = 1;
        ms.lastgoalareanum = 2;
        let target = ai.movement_view_target(&ms, Some(&goal), TFL_DEFAULT, 30.0);
        assert_eq!(target, Some([30.0, 0.0, 24.0]));

        // Predict visible: reach start visible from goal (clear trace).
        let target = ai.predict_visible_position([0.0, 0.0, 24.0], 1, Some(&goal), TFL_DEFAULT);
        assert_eq!(target, Some([40.0, 0.0, 24.0]));
    }

    #[test]
    fn move_in_direction_walk_and_swim() {
        let mut world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_WALK);
        let mut router = Router::new(&aas);
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        let mut ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        assert!(ai.move_in_direction(&mut ms, &mut ea, [1.0, 0.0, 0.0], 400.0, MOVE_WALK));
        assert_eq!(ea.input().dir, [1.0, 0.0, 0.0]);
        assert_eq!(ea.input().speed, 400.0);
        assert_ne!(ms.moveflags & MFL_ONGROUND, 0);

        drop(ai);
        world.contents = CONTENTS_WATER;
        let ai = make_ai(&world, &aas, &mut router, vec![]);
        let mut ea = ElementaryActions::new();
        assert!(ai.move_in_direction(&mut ms, &mut ea, [0.0, 3.0, 4.0], 200.0, MOVE_WALK));
        assert_eq!(ea.input().dir, [0.0, 0.6, 0.8]);
    }

    #[test]
    fn move_to_goal_grounded_dispatch() {
        let world = FakeWorld::flat();
        let aas = two_area_aas(TRAVEL_WALK);
        let mut router = Router::new(&aas);
        let mut ai = make_ai(&world, &aas, &mut router, vec![]);
        ai.now = 10.0;
        let goal = MoveGoal {
            origin: [60.0, 0.0, 24.0],
            areanum: 2,
            entitynum: 0,
        };
        let mut ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        let mut result = MoveResult::default();
        ai.move_to_goal(&mut ms, &mut ea, Some(&goal), TFL_DEFAULT, &mut result);
        assert!(!result.failure);
        assert_eq!(result.traveltype, TRAVEL_WALK);
        assert_eq!(result.movedir, [1.0, 0.0, 0.0]);
        assert_eq!(ea.input().speed, 400.0);
        assert_eq!(ms.lastreachnum, 1);
        assert_eq!(ms.lastareanum, 1);
        assert_eq!(ms.reachareanum, 1);
        assert_eq!(ms.reachability_time, 15.0); // now + 5
        assert_eq!(ms.avoidreach[0], 1);
        assert_eq!(ms.avoidreachtimes[0], 16.0); // now + AVOIDREACH_TIME
        assert_eq!(ms.lastorigin, ms.origin);

        // Same area/goal next think: reachability reused.
        ai.now = 10.1;
        let mut ea = ElementaryActions::new();
        ai.move_to_goal(&mut ms, &mut ea, Some(&goal), TFL_DEFAULT, &mut result);
        assert!(!result.failure);
        assert_eq!(ms.lastreachnum, 1);
        assert_eq!(ms.avoidreachtries[0], 1); // not re-added

        // In the goal area: straight at the goal origin.
        let mut world2 = FakeWorld::flat();
        world2.area_num = 2;
        let mut ai2 = make_ai(&world2, &aas, &mut router, vec![]);
        ms.origin = [50.0, 0.0, 24.0];
        let mut ea = ElementaryActions::new();
        ai2.move_to_goal(&mut ms, &mut ea, Some(&goal), TFL_DEFAULT, &mut result);
        assert_eq!(result.traveltype, TRAVEL_WALK);
        assert_eq!(ea.input().speed, 40.0); // dist 10 -> 4*10
        assert_eq!(ms.lastreachnum, 0);

        // No goal: failure, stale movedir/weapon preserved.
        result.movedir = [9.0, 9.0, 9.0];
        result.weapon = 4;
        let mut ea = ElementaryActions::new();
        ai2.move_to_goal(&mut ms, &mut ea, None, TFL_DEFAULT, &mut result);
        assert!(result.failure);
        assert_eq!(result.movedir, [9.0, 9.0, 9.0]);
        assert_eq!(result.weapon, 4);
    }

    #[test]
    fn move_to_goal_insolid_and_airborne() {
        // Grounded but no area: in-solid failure.
        let mut world = FakeWorld::flat();
        world.area_num = 0;
        let aas = two_area_aas(TRAVEL_JUMP);
        let mut router = Router::new(&aas);
        let mut ai = make_ai(&world, &aas, &mut router, vec![]);
        let goal = MoveGoal {
            origin: [60.0, 0.0, 24.0],
            areanum: 2,
            entitynum: 0,
        };
        let mut ms = bot([0.0, 0.0, 24.0]);
        let mut ea = ElementaryActions::new();
        let mut result = MoveResult::default();
        ai.move_to_goal(&mut ms, &mut ea, Some(&goal), TFL_DEFAULT, &mut result);
        assert!(result.failure);
        assert!(result.blocked);
        assert_eq!(result.result_type, RESULTTYPE_INSOLIDAREA);

        // Airborne finishing a jump.
        let world = FakeWorld::flat();
        let mut ai = make_ai(&world, &aas, &mut router, vec![]);
        ms.origin = [100.0, 0.0, 200.0];
        ms.velocity = [0.0, 0.0, -100.0];
        ms.moveflags = 0;
        ms.lastreachnum = 1;
        ms.jumpreach = 1;
        let mut ea = ElementaryActions::new();
        ai.move_to_goal(&mut ms, &mut ea, Some(&goal), TFL_DEFAULT, &mut result);
        assert_eq!(result.traveltype, TRAVEL_JUMP);
        assert_eq!(ea.input().speed, 400.0); // 800 capped
        assert_eq!(result.movedir, [-1.0, 0.0, 0.0]);
    }
}
