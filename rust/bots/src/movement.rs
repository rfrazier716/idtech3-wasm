//! Movement prediction: the deterministic physics half of botlib.
//!
//! Ported from `engine/code/botlib/be_aas_move.c` (settings,
//! `AAS_PredictClientMovement` and helpers) plus the prediction
//! parts of `be_ai_move.c` (`BotCheckBarrierJump`, `BotGapDistance`,
//! `BotAirControl`, swim/ladder/jumppad direction helpers). Line
//! citations below are to those C files unless noted.
//!
//! The C code queries the AAS world through globals
//! (`aasworld`, `AAS_TraceClientBBox`, `AAS_PointContents`, ...).
//! Here those queries are the [`MovementWorld`] trait, implemented
//! by the AAS module (M2) / test fakes. Everything else — frame
//! stepping, friction, acceleration, step-up, stop events — is
//! reproduced operation-for-operation, including C quirks, which
//! are flagged `QUIRK:` where they occur.
//!
//! Scope cuts (M3 decision layer, per `lib.rs`): the `BotTravel_*`
//! executors that drive elementary actions, `BotWalkInDirection`
//! accept/reject policy, and water-jump travel (uses `crandom()`,
//! `be_ai_move.c:1540,1585`, so not exact-testable). The pure
//! direction/speed computations those executors use are here.

use alloc::vec::Vec;

use crate::Vec3;

// ---------------------------------------------------------------------------
// Constants (aasfile.h / be_aas.h / surfaceflags.h)
// ---------------------------------------------------------------------------

/// `PRESENCE_NONE` (aasfile.h:32).
pub const PRESENCE_NONE: i32 = 1;
/// `PRESENCE_NORMAL` (aasfile.h:33).
pub const PRESENCE_NORMAL: i32 = 2;
/// `PRESENCE_CROUCH` (aasfile.h:34).
pub const PRESENCE_CROUCH: i32 = 4;

/// `FACE_LADDER` (aasfile.h:65).
pub const FACE_LADDER: i32 = 2;
/// `AREA_LADDER` (aasfile.h:93).
pub const AREA_LADDER: i32 = 2;

/// `AREACONTENTS_WATER` (aasfile.h:73).
pub const AREACONTENTS_WATER: i32 = 1;
/// `AREACONTENTS_LAVA` (aasfile.h:74).
pub const AREACONTENTS_LAVA: i32 = 2;
/// `AREACONTENTS_SLIME` (aasfile.h:75).
pub const AREACONTENTS_SLIME: i32 = 4;
/// `AREACONTENTS_CLUSTERPORTAL` (aasfile.h:76).
pub const AREACONTENTS_CLUSTERPORTAL: i32 = 8;
/// `AREACONTENTS_TELEPORTER` (aasfile.h:79).
pub const AREACONTENTS_TELEPORTER: i32 = 64;
/// `AREACONTENTS_JUMPPAD` (aasfile.h:80).
pub const AREACONTENTS_JUMPPAD: i32 = 128;

/// `CONTENTS_SOLID` (qcommon/surfaceflags.h:30).
pub const CONTENTS_SOLID: i32 = 1;
/// `CONTENTS_LAVA` (qcommon/surfaceflags.h:31).
pub const CONTENTS_LAVA: i32 = 8;
/// `CONTENTS_SLIME` (qcommon/surfaceflags.h:32).
pub const CONTENTS_SLIME: i32 = 16;
/// `CONTENTS_WATER` (qcommon/surfaceflags.h:33).
pub const CONTENTS_WATER: i32 = 32;

// Prediction stop events, `SE_*` (be_aas.h:163-176).
pub const SE_NONE: i32 = 0;
pub const SE_HITGROUND: i32 = 1;
pub const SE_LEAVEGROUND: i32 = 2;
pub const SE_ENTERWATER: i32 = 4;
pub const SE_ENTERSLIME: i32 = 8;
pub const SE_ENTERLAVA: i32 = 16;
pub const SE_HITGROUNDDAMAGE: i32 = 32;
pub const SE_GAP: i32 = 64;
pub const SE_TOUCHJUMPPAD: i32 = 128;
pub const SE_TOUCHTELEPORTER: i32 = 256;
pub const SE_ENTERAREA: i32 = 512;
pub const SE_HITGROUNDAREA: i32 = 1024;
pub const SE_HITBOUNDINGBOX: i32 = 2048;
pub const SE_TOUCHCLUSTERPORTAL: i32 = 4096;

/// `PREDICTIONTIME_JUMP` seconds (be_ai_move.c:93). Callers predict
/// `PREDICTIONTIME_JUMP / 0.1` frames for a jump (be_ai_move.c:1148).
pub const PREDICTIONTIME_JUMP: f32 = 3.0;
/// `PREDICTIONTIME_MOVE` seconds (be_ai_move.c:94).
pub const PREDICTIONTIME_MOVE: f32 = 2.0;

// ---------------------------------------------------------------------------
// Settings: phys_* libvars (be_aas_move.c:74-97, AAS_InitSettings)
// ---------------------------------------------------------------------------

/// The `phys_*` libvars of `aas_settings_t` (be_aas_def.h:83-102),
/// with the defaults `AAS_InitSettings` installs
/// (be_aas_move.c:76-97). These are named Q3-movement coupling:
/// a game with different physics overrides the libvars, and the
/// prediction must follow. The `rs_*` routing costs set in the
/// same C function (be_aas_move.c:98-114) belong to the routing
/// module, not here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysSettings {
    /// `phys_gravitydirection`, hardcoded `{0,0,-1}`
    /// (be_aas_move.c:76-78); not actually read by prediction,
    /// which assumes -z throughout.
    pub gravity_direction: Vec3,
    /// `phys_friction` default `"6"` (be_aas_move.c:79).
    pub friction: f32,
    /// `phys_stopspeed` default `"100"` (be_aas_move.c:80).
    pub stopspeed: f32,
    /// `phys_gravity` default `"800"` (be_aas_move.c:81).
    pub gravity: f32,
    /// `phys_waterfriction` default `"1"` (be_aas_move.c:82).
    pub waterfriction: f32,
    /// `phys_watergravity` default `"400"` (be_aas_move.c:83).
    pub watergravity: f32,
    /// `phys_maxvelocity` default `"320"` (be_aas_move.c:84).
    pub maxvelocity: f32,
    /// `phys_maxwalkvelocity` default `"320"` (be_aas_move.c:85).
    pub maxwalkvelocity: f32,
    /// `phys_maxcrouchvelocity` default `"100"` (be_aas_move.c:86).
    pub maxcrouchvelocity: f32,
    /// `phys_maxswimvelocity` default `"150"` (be_aas_move.c:87).
    pub maxswimvelocity: f32,
    /// `phys_walkaccelerate` default `"10"` (be_aas_move.c:88).
    pub walkaccelerate: f32,
    /// `phys_airaccelerate` default `"1"` (be_aas_move.c:89).
    pub airaccelerate: f32,
    /// `phys_swimaccelerate` default `"4"` (be_aas_move.c:90).
    pub swimaccelerate: f32,
    /// `phys_maxstep` default `"19"` (be_aas_move.c:91).
    /// NOTE: botlib.h:461 documents `"18"`; the code wins.
    pub maxstep: f32,
    /// `phys_maxsteepness` default `"0.7"` (be_aas_move.c:92):
    /// minimum `dot(plane_normal, up)` to count as ground.
    pub maxsteepness: f32,
    /// `phys_maxwaterjump` default `"18"` (be_aas_move.c:93).
    /// Read by reachability derivation, not by prediction.
    pub maxwaterjump: f32,
    /// `phys_maxbarrier` default `"33"` (be_aas_move.c:94).
    pub maxbarrier: f32,
    /// `phys_jumpvel` default `"270"` (be_aas_move.c:95).
    pub jumpvel: f32,
    /// `phys_falldelta5` default `"40"` (be_aas_move.c:96).
    /// Read by reachability derivation, not by prediction.
    pub falldelta5: f32,
    /// `phys_falldelta10` default `"60"` (be_aas_move.c:97).
    /// Read by reachability derivation, not by prediction.
    pub falldelta10: f32,
}

impl PhysSettings {
    /// Libvar defaults from `AAS_InitSettings` (be_aas_move.c:76-97).
    pub const DEFAULT: Self = Self {
        gravity_direction: [0.0, 0.0, -1.0],
        friction: 6.0,
        stopspeed: 100.0,
        gravity: 800.0,
        waterfriction: 1.0,
        watergravity: 400.0,
        maxvelocity: 320.0,
        maxwalkvelocity: 320.0,
        maxcrouchvelocity: 100.0,
        maxswimvelocity: 150.0,
        walkaccelerate: 10.0,
        airaccelerate: 1.0,
        swimaccelerate: 4.0,
        maxstep: 19.0,
        maxsteepness: 0.7,
        maxwaterjump: 18.0,
        maxbarrier: 33.0,
        jumpvel: 270.0,
        falldelta5: 40.0,
        falldelta10: 60.0,
    };
}

impl Default for PhysSettings {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The separate `sv_*` libvars `be_ai_move.c` reads for its own
/// checks (be_ai_move.c:3528-3530). These deliberately differ from
/// the `phys_*` values above (step 18 vs 19, barrier 32 vs 33):
/// barrier/gap checks use these, prediction uses `phys_*`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AiMoveLibVars {
    /// Libvar `"sv_step"` default `"18"` (be_ai_move.c:3528),
    /// stored in C variable `sv_maxstep`.
    pub sv_maxstep: f32,
    /// Libvar `"sv_maxbarrier"` default `"32"` (be_ai_move.c:3529).
    pub sv_maxbarrier: f32,
    /// Libvar `"sv_gravity"` default `"800"` (be_ai_move.c:3530).
    pub sv_gravity: f32,
}

impl AiMoveLibVars {
    pub const DEFAULT: Self = Self {
        sv_maxstep: 18.0,
        sv_maxbarrier: 32.0,
        sv_gravity: 800.0,
    };
}

impl Default for AiMoveLibVars {
    fn default() -> Self {
        Self::DEFAULT
    }
}

// ---------------------------------------------------------------------------
// World queries (the AAS globals, as a trait)
// ---------------------------------------------------------------------------

/// `aas_trace_t` (be_aas.h:83-93): box swept through the AAS world.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AasTrace {
    pub startsolid: bool,
    /// 1.0 = didn't hit anything.
    pub fraction: f32,
    pub endpos: Vec3,
    /// Entity blocking the trace.
    pub ent: i32,
    /// Last area the trace was in (0 if none).
    pub lastarea: i32,
    /// Area blocking the trace (0 if none).
    pub area: i32,
    /// Plane that was hit.
    pub planenum: i32,
}

/// The fields of `bsp_trace_t` movement reads (botlib.h:120-137).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BspTrace {
    pub startsolid: bool,
    pub fraction: f32,
    pub endpos: Vec3,
}

/// One face of an area, as `AAS_AgainstLadder` inspects it
/// (be_aas_move.c:154-172): face flags, the plane already flipped
/// for the face's side (`planes[face->planenum ^ side]`,
/// be_aas_move.c:165), and whether the queried origin is inside
/// the face (`AAS_PointInsideFace(..., 0.1f)`, be_aas_move.c:169).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderFace {
    pub faceflags: i32,
    pub plane_normal: Vec3,
    pub plane_dist: f32,
    pub origin_inside: bool,
}

/// AAS world queries movement prediction depends on. Each method
/// is the C function of the corresponding name; the AAS module
/// implements this over the loaded `.aas` world.
pub trait MovementWorld {
    /// `AAS_TraceClientBBox(start, end, presencetype, passent)`.
    fn trace_client_bbox(
        &self,
        start: Vec3,
        end: Vec3,
        presencetype: i32,
        passent: i32,
    ) -> AasTrace;
    /// `AAS_Trace(start, mins, maxs, end, passent, contents)`;
    /// `None` mins/maxs is C's `NULL` (point trace).
    fn trace_bsp(
        &self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        passent: i32,
        contents: i32,
    ) -> BspTrace;
    /// `AAS_PointContents(point)` (`CONTENTS_*` bits).
    fn point_contents(&self, point: Vec3) -> i32;
    /// `AAS_PointAreaNum(point)` (0 = no area / solid).
    fn point_area_num(&self, point: Vec3) -> i32;
    /// `aasworld.areasettings[areanum].contents`
    /// (`AREACONTENTS_*` bits). C indexes unchecked, including
    /// areanum 0; implementations must answer for 0.
    fn area_contents(&self, areanum: i32) -> i32;
    /// `aasworld.areasettings[areanum].areaflags` (`AREA_*` bits).
    fn area_flags(&self, areanum: i32) -> i32;
    /// `aasworld.areasettings[areanum].presencetype`.
    fn area_presence_type(&self, areanum: i32) -> i32;
    /// `AAS_PlaneFromNum(planenum)->normal`.
    fn plane_normal(&self, planenum: i32) -> Vec3;
    /// `AAS_TraceAreas(start, end, areas, points, maxareas)`:
    /// (areanum, entry point) pairs in trace order.
    fn trace_areas(&self, start: Vec3, end: Vec3, maxareas: i32) -> Vec<(i32, Vec3)>;
    /// Faces of an area for `AAS_AgainstLadder`
    /// (be_aas_move.c:154-172), in face-index order.
    fn ladder_faces(&self, areanum: i32, origin: Vec3) -> Vec<LadderFace>;

    /// `AAS_PointPresenceType(point)` (be_aas_sample.c:340-349).
    /// The C also returns 0 when no AAS is loaded
    /// (be_aas_sample.c:344); this default cannot know that, so a
    /// world that can be unloaded should override.
    fn point_presence_type(&self, point: Vec3) -> i32 {
        let areanum = self.point_area_num(point);
        if areanum == 0 {
            return PRESENCE_NONE;
        }
        self.area_presence_type(areanum)
    }
}

// ---------------------------------------------------------------------------
// Small vector helpers (q_math.c semantics)
// ---------------------------------------------------------------------------

/// Deterministic `f32` Newton `sqrt` through the shared math
/// crate, preserving the exact bot trajectory rounding. Inputs are
/// squared lengths or heights; non-positive input yields 0 where C
/// `sqrt` yields NaN (only reachable via negative gravity settings).
fn sqrt(value: f32) -> f32 {
    math::sqrt_f32_newton(value)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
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

/// `AngleVectors` forward/right (q_math.c:489-520), angles in
/// degrees as `[pitch, yaw, roll]`, using the shared `f32`
/// degree trig helper for corpus-exact bot movement vectors.
fn angle_vectors(angles: Vec3) -> (Vec3, Vec3) {
    let (sy, cy) = math::sin_cos_deg_f32(angles[1]);
    let (sp, cp) = math::sin_cos_deg_f32(angles[0]);
    let (sr, cr) = math::sin_cos_deg_f32(angles[2]);
    let forward = [cp * cy, cp * sy, -sp];
    let right = [-sr * sp * cy - cr * -sy, -sr * sp * sy - cr * cy, -sr * cp];
    (forward, right)
}

// ---------------------------------------------------------------------------
// Presence bounding boxes, movedir, simple queries
// ---------------------------------------------------------------------------

/// `AAS_PresenceTypeBoundingBox` (be_aas_sample.c:72-88).
/// QUIRK: an unknown presence type prints `PRT_FATAL` in C and
/// falls back to the crouch box (be_aas_sample.c:81-85); the
/// fallback is kept, the print is not.
pub fn presence_type_bounding_box(presencetype: i32) -> (Vec3, Vec3) {
    // be_aas_sample.c:76-77
    let boxmins = [
        [0.0, 0.0, 0.0],
        [-15.0, -15.0, -24.0],
        [-15.0, -15.0, -24.0],
    ];
    let boxmaxs = [[0.0, 0.0, 0.0], [15.0, 15.0, 32.0], [15.0, 15.0, 8.0]];
    let index = if presencetype == PRESENCE_NORMAL {
        1
    } else {
        // PRESENCE_CROUCH and unknown both land here.
        2
    };
    (boxmins[index], boxmaxs[index])
}

/// `AAS_SetMovedir` (be_aas_move.c:235-253): the sentinel angles
/// `{0,-1,0}` / `{0,-2,0}` mean straight up / down (jumppad and
/// mover directions in `.aas` data); anything else is the
/// `AngleVectors` forward.
pub fn set_movedir(angles: Vec3) -> Vec3 {
    if angles == [0.0, -1.0, 0.0] {
        [0.0, 0.0, 1.0] // MOVEDIR_UP, be_aas_move.c:231
    } else if angles == [0.0, -2.0, 0.0] {
        [0.0, 0.0, -1.0] // MOVEDIR_DOWN, be_aas_move.c:233
    } else {
        angle_vectors(angles).0
    }
}

/// `AAS_DropToFloor` (be_aas_move.c:56-67): trace 100 units down;
/// `None` if the start is solid, else the dropped origin.
pub fn drop_to_floor<W: MovementWorld>(
    world: &W,
    origin: Vec3,
    mins: Vec3,
    maxs: Vec3,
) -> Option<Vec3> {
    let mut end = origin;
    end[2] -= 100.0;
    let trace = world.trace_bsp(origin, Some(mins), Some(maxs), end, 0, CONTENTS_SOLID);
    if trace.startsolid {
        return None;
    }
    Some(trace.endpos)
}

/// `AAS_Swimming` (be_aas_move.c:215-225): liquid contents 2 units
/// below the origin. Lava and slime count as swimming.
pub fn swimming<W: MovementWorld>(world: &W, origin: Vec3) -> bool {
    let mut testorg = origin;
    testorg[2] -= 2.0;
    world.point_contents(testorg) & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER) != 0
}

/// `AAS_OnGround` (be_aas_move.c:185-207): a client-bbox trace 10
/// units down hits a plane no steeper than `phys_maxsteepness`.
/// QUIRK: the steepness test here is `< maxsteepness` rejects
/// (be_aas_move.c:204), while prediction's landing test is
/// `> maxsteepness` accepts — a plane at exactly the threshold is
/// ground here but not a landing there.
pub fn on_ground<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    origin: Vec3,
    presencetype: i32,
    passent: i32,
) -> bool {
    let mut end = origin;
    end[2] -= 10.0;
    let trace = world.trace_client_bbox(origin, end, presencetype, passent);
    if trace.startsolid {
        return false;
    }
    if trace.fraction >= 1.0 {
        return false;
    }
    if origin[2] - trace.endpos[2] > 10.0 {
        return false;
    }
    let normal = world.plane_normal(trace.planenum);
    // Written as C's reject test (be_aas_move.c:204), not
    // `>=`, so a NaN normal behaves as in C.
    #[allow(clippy::needless_bool)]
    if dot(normal, [0.0, 0.0, 1.0]) < settings.maxsteepness {
        false
    } else {
        true
    }
}

/// `AAS_AgainstLadder` (be_aas_move.c:123-176): probe the origin
/// and four 1-unit offsets for an area (be_aas_move.c:132-149),
/// require a ladder area with normal presence, then a ladder face
/// whose plane is within 3 units and contains the origin.
pub fn against_ladder<W: MovementWorld>(world: &W, origin: Vec3) -> bool {
    // Probe sequence exactly as C mutates `org` cumulatively:
    // (0,0), (+1,0), (+1,+1), (-1,+1), (-1,-1) relative offsets.
    let mut org = origin;
    let mut areanum = world.point_area_num(org);
    if areanum == 0 {
        org[0] += 1.0;
        areanum = world.point_area_num(org);
        if areanum == 0 {
            org[1] += 1.0;
            areanum = world.point_area_num(org);
            if areanum == 0 {
                org[0] -= 2.0;
                areanum = world.point_area_num(org);
                if areanum == 0 {
                    org[1] -= 2.0;
                    areanum = world.point_area_num(org);
                }
            }
        }
    }
    if areanum == 0 {
        return false;
    }
    if world.area_flags(areanum) & AREA_LADDER == 0 {
        return false;
    }
    // Crouch-only areas don't count (be_aas_move.c:152).
    if world.area_presence_type(areanum) & PRESENCE_NORMAL == 0 {
        return false;
    }
    for face in world.ladder_faces(areanum, origin) {
        if face.faceflags & FACE_LADDER == 0 {
            continue;
        }
        if (dot(face.plane_normal, origin) - face.plane_dist).abs() < 3.0 && face.origin_inside {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Acceleration / friction (be_aas_move.c:364-412)
// ---------------------------------------------------------------------------

/// `AAS_Accelerate` (be_aas_move.c:364-385), Q2-style: accelerate
/// along `wishdir` (assumed normalized) toward `wishspeed`,
/// capped so the component along `wishdir` never overshoots.
pub fn accelerate(velocity: &mut Vec3, frametime: f32, wishdir: Vec3, wishspeed: f32, accel: f32) {
    let currentspeed = dot(*velocity, wishdir);
    let addspeed = wishspeed - currentspeed;
    if addspeed <= 0.0 {
        return;
    }
    let mut accelspeed = accel * frametime * wishspeed;
    if accelspeed > addspeed {
        accelspeed = addspeed;
    }
    for i in 0..3 {
        velocity[i] += accelspeed * wishdir[i];
    }
}

/// `AAS_ApplyFriction` (be_aas_move.c:391-412): horizontal-only
/// friction; below `stopspeed` the control speed floors at
/// `stopspeed`, so slow movement stops dead. `vel[2]` untouched.
pub fn apply_friction(vel: &mut Vec3, friction: f32, stopspeed: f32, frametime: f32) {
    let speed = sqrt(vel[0] * vel[0] + vel[1] * vel[1]);
    if speed != 0.0 {
        let control = if speed < stopspeed { stopspeed } else { speed };
        let mut newspeed = speed - frametime * control * friction;
        if newspeed < 0.0 {
            newspeed = 0.0;
        }
        newspeed /= speed;
        vel[0] *= newspeed;
        vel[1] *= newspeed;
    }
}

// ---------------------------------------------------------------------------
// Jump velocity computations
// ---------------------------------------------------------------------------

/// Hardcoded splash-damage coupling of `AAS_WeaponJumpZVelocity`
/// (be_aas_move.c:290-339). Botlib reimplements the game's radius
/// damage knockback instead of asking the game; every constant
/// below is a game-code value frozen into botlib.
pub mod weapon_jump_coupling {
    /// Rocket spawn offset `{8, 8, -8}` (be_aas_move.c:296).
    pub const ROCKET_OFFSET: [f32; 3] = [8.0, 8.0, -8.0];
    /// Bot bounding box mins `{-16,-16,-24}` (be_aas_move.c:297).
    /// NOTE: wider than the AAS presence box (±15).
    pub const BOT_MINS: [f32; 3] = [-16.0, -16.0, -24.0];
    /// Bot bounding box maxs `{16,16,32}` (be_aas_move.c:298).
    pub const BOT_MAXS: [f32; 3] = [16.0, 16.0, 32.0];
    /// View height added to origin before the offset
    /// (be_aas_move.c:307).
    pub const VIEW_OFFSET_Z: f32 = 8.0;
    /// Downward trace length to the impact point
    /// (be_aas_move.c:313).
    pub const TRACE_LENGTH: f32 = 500.0;
    /// Splash falloff: `points = radiusdamage - 0.5 * dist`
    /// (be_aas_move.c:319).
    pub const SPLASH_FALLOFF: f32 = 0.5;
    /// The rocket's owner takes half damage (be_aas_move.c:322).
    pub const OWNER_DAMAGE_FACTOR: f32 = 0.5;
    /// Bot mass 200 (be_aas_move.c:324, from `PutClientInServer`).
    pub const MASS: f32 = 200.0;
    /// Knockback scale: `1600 * knockback / mass`
    /// (be_aas_move.c:331, "the rocket jump hack").
    pub const KNOCKBACK_SCALE: f32 = 1600.0;
    /// Rocket radius damage 120 (be_aas_move.c:343, from
    /// `Weapon_RocketLauncher_Fire`).
    pub const ROCKET_RADIUS_DAMAGE: f32 = 120.0;
}

/// `AAS_WeaponJumpZVelocity` (be_aas_move.c:290-339): z velocity
/// from firing straight down at `origin` plus `phys_jumpvel`.
/// Traces from the rocket spawn point to find the impact, applies
/// the hardcoded splash coupling above.
pub fn weapon_jump_z_velocity<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    origin: Vec3,
    radiusdamage: f32,
) -> f32 {
    use weapon_jump_coupling as c;
    // Look straight down (be_aas_move.c:302-304).
    let viewangles = [90.0, 0.0, 0.0];
    let (forward, right) = angle_vectors(viewangles);
    let mut start = origin;
    start[2] += c::VIEW_OFFSET_Z;
    start[0] += forward[0] * c::ROCKET_OFFSET[0] + right[0] * c::ROCKET_OFFSET[1];
    start[1] += forward[1] * c::ROCKET_OFFSET[0] + right[1] * c::ROCKET_OFFSET[1];
    start[2] +=
        forward[2] * c::ROCKET_OFFSET[0] + right[2] * c::ROCKET_OFFSET[1] + c::ROCKET_OFFSET[2];
    let end = [
        start[0] + c::TRACE_LENGTH * forward[0],
        start[1] + c::TRACE_LENGTH * forward[1],
        start[2] + c::TRACE_LENGTH * forward[2],
    ];
    // passent 1, CONTENTS_SOLID (be_aas_move.c:315).
    let bsptrace = world.trace_bsp(start, None, None, end, 1, CONTENTS_SOLID);
    // Damage measured to the bbox center (be_aas_move.c:317-318).
    let v = [
        c::BOT_MINS[0] + c::BOT_MAXS[0],
        c::BOT_MINS[1] + c::BOT_MAXS[1],
        c::BOT_MINS[2] + c::BOT_MAXS[2],
    ];
    let center = [
        origin[0] + 0.5 * v[0],
        origin[1] + 0.5 * v[1],
        origin[2] + 0.5 * v[2],
    ];
    let to_impact = [
        bsptrace.endpos[0] - center[0],
        bsptrace.endpos[1] - center[1],
        bsptrace.endpos[2] - center[2],
    ];
    let mut points = radiusdamage - c::SPLASH_FALLOFF * length(to_impact);
    if points < 0.0 {
        points = 0.0;
    }
    points *= c::OWNER_DAMAGE_FACTOR;
    // Knockback equals damage points (be_aas_move.c:326).
    let knockback = points;
    let mut dir = [
        origin[0] - bsptrace.endpos[0],
        origin[1] - bsptrace.endpos[1],
        origin[2] - bsptrace.endpos[2],
    ];
    normalize(&mut dir);
    let kvel_z = dir[2] * (c::KNOCKBACK_SCALE * knockback / c::MASS);
    kvel_z + settings.jumpvel
}

/// `AAS_RocketJumpZVelocity` (be_aas_move.c:341-345).
pub fn rocket_jump_z_velocity<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    origin: Vec3,
) -> f32 {
    weapon_jump_z_velocity(
        world,
        settings,
        origin,
        weapon_jump_coupling::ROCKET_RADIUS_DAMAGE,
    )
}

/// `AAS_BFGJumpZVelocity` (be_aas_move.c:352-361).
/// QUIRK (C bug, preserved): the comment says BFG radius damage
/// is 1000, but the code passes 120, identical to the rocket
/// (be_aas_move.c:359). BFG jump prediction therefore equals
/// rocket jump prediction.
pub fn bfg_jump_z_velocity<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    origin: Vec3,
) -> f32 {
    weapon_jump_z_velocity(world, settings, origin, 120.0)
}

/// `AAS_HorizontalVelocityForJump` (be_aas_move.c:1051-1090):
/// horizontal speed needed to jump from `start` to `end` with
/// initial z velocity `zvel`. Returns `(possible, velocity)`;
/// when impossible the velocity is `phys_maxvelocity`.
pub fn horizontal_velocity_for_jump(
    settings: &PhysSettings,
    zvel: f32,
    start: Vec3,
    end: Vec3,
) -> (bool, f32) {
    let gravity = settings.gravity;
    let maxvelocity = settings.maxvelocity;
    // Maximum jump height and fall from the parabola top
    // (be_aas_move.c:1061-1064).
    let maxjump = 0.5 * gravity * (zvel / gravity) * (zvel / gravity);
    let top = start[2] + maxjump;
    let height2fall = top - end[2];
    if height2fall < 0.0 {
        return (false, maxvelocity);
    }
    let t = sqrt(height2fall / (0.5 * gravity));
    let dir = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    if t + zvel / gravity == 0.0 {
        return (false, maxvelocity);
    }
    let velocity = sqrt(dir[0] * dir[0] + dir[1] * dir[1]) / (t + zvel / gravity);
    if velocity > maxvelocity {
        return (false, maxvelocity);
    }
    (true, velocity)
}

/// `AAS_ClipToBBox` (be_aas_move.c:414-482): clip the segment
/// `start`->`end` against the entity bbox `mins`/`maxs` expanded
/// by the presence box. On a hit, fills `trace` and returns true.
/// QUIRK: `trace.endpos = end` and `trace.fraction = 1` are
/// written before any test (be_aas_move.c:424-425), so even a
/// miss rewrites the caller's trace — prediction's
/// `SE_HITBOUNDINGBOX` check thereby erases a wall hit's
/// fraction. Preserved.
/// QUIRK: a start inside the expanded box can "hit" with a
/// negative fraction (no inside test in C).
pub fn clip_to_bbox(
    trace: &mut AasTrace,
    start: Vec3,
    end: Vec3,
    presencetype: i32,
    mins: Vec3,
    maxs: Vec3,
) -> bool {
    let (bboxmins, bboxmaxs) = presence_type_bounding_box(presencetype);
    let absmins = [
        mins[0] - bboxmaxs[0],
        mins[1] - bboxmaxs[1],
        mins[2] - bboxmaxs[2],
    ];
    let absmaxs = [
        maxs[0] - bboxmins[0],
        maxs[1] - bboxmins[1],
        maxs[2] - bboxmins[2],
    ];
    trace.endpos = end;
    trace.fraction = 1.0;
    for i in 0..3 {
        if start[i] < absmins[i] && end[i] < absmins[i] {
            return false;
        }
        if start[i] > absmaxs[i] && end[i] > absmaxs[i] {
            return false;
        }
    }
    let dir = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let mut frac = 1.0f32;
    let mut hit_axis: Option<usize> = None;
    for i in 0..3 {
        let planedist = if dir[i] > 0.0 { absmins[i] } else { absmaxs[i] };
        let front = start[i] - planedist;
        let back = end[i] - planedist;
        frac = front / (front - back);
        // Between the bounding planes of the other two axes?
        let mut side = i + 1;
        if side > 2 {
            side = 0;
        }
        let mut mid = [0.0f32; 3];
        mid[side] = start[side] + dir[side] * frac;
        if mid[side] > absmins[side] && mid[side] < absmaxs[side] {
            side += 1;
            if side > 2 {
                side = 0;
            }
            mid[side] = start[side] + dir[side] * frac;
            if mid[side] > absmins[side] && mid[side] < absmaxs[side] {
                hit_axis = Some(i);
                break;
            }
        }
    }
    if hit_axis.is_some() {
        trace.startsolid = false;
        trace.fraction = frac;
        trace.ent = 0;
        trace.planenum = 0;
        trace.area = 0;
        trace.lastarea = 0;
        for j in 0..3 {
            trace.endpos[j] = start[j] + dir[j] * frac;
        }
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// Client movement prediction (be_aas_move.c:493-1020)
// ---------------------------------------------------------------------------

/// `aas_clientmove_t` (be_aas.h:178-192): prediction result.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClientMove {
    pub endpos: Vec3,
    pub endarea: i32,
    pub velocity: Vec3,
    /// Last trace of the prediction.
    pub trace: AasTrace,
    pub presencetype: i32,
    /// `SE_*` event that stopped the prediction.
    pub stopevent: i32,
    pub endcontents: i32,
    /// Time predicted ahead. QUIRK: on a stop event this is
    /// `n * frametime` for the frame that stopped, not including
    /// that frame (e.g. be_aas_move.c:677).
    pub time: f32,
    /// Frames predicted ahead; same off-by-one as `time` on stop
    /// events, `maxframes` when prediction runs out.
    pub frames: i32,
}

/// Inputs of `AAS_ClientMovementPrediction`
/// (be_aas_move.c:493-500). The C `visualize` debug-line flag is
/// dropped; it only drew lines (be_aas_move.c:652-657).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredictParams {
    pub entnum: i32,
    pub origin: Vec3,
    pub presencetype: i32,
    pub onground: bool,
    pub velocity: Vec3,
    /// Client command movement; z > 1 jumps, z < -300 crouches
    /// (be_aas_move.c:570,578).
    pub cmdmove: Vec3,
    /// Frames `cmdmove` stays valid.
    pub cmdframes: i32,
    pub maxframes: i32,
    /// Duration of one predicted frame; `<= 0` becomes 0.1
    /// (be_aas_move.c:519). The physics constants assume 0.1 in
    /// several places (flagged below); other values reproduce
    /// C's behavior, quirks included.
    pub frametime: f32,
    /// `SE_*` mask of events that stop the prediction.
    pub stopevent: i32,
    pub stopareanum: i32,
}

/// `AAS_ClientMovementPrediction` (be_aas_move.c:493-981).
/// Returns `None` only for C's endless-collision-loop bail-out
/// (`++j > 20`, be_aas_move.c:878), where C returns `qfalse`
/// with the move struct left zeroed.
///
/// Out-of-water jumping and grappling are not included, as in C
/// (be_aas_move.c:487-488).
pub fn client_movement_prediction<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    params: &PredictParams,
    mins: Vec3,
    maxs: Vec3,
) -> Option<ClientMove> {
    let frametime = if params.frametime <= 0.0 {
        0.1
    } else {
        params.frametime
    };
    // phys_jumpvel is pre-scaled by frametime (be_aas_move.c:534);
    // the other phys_* values are used raw.
    let phys_jumpvel = settings.jumpvel * frametime;

    let mut presencetype = params.presencetype;
    let mut onground = params.onground;
    // Start 0.25 above the origin (be_aas_move.c:540-541).
    let mut org = params.origin;
    org[2] += 0.25;
    // Per-frame displacement, not velocity (be_aas_move.c:543).
    let mut frame_test_vel = scale(params.velocity, frametime);
    let mut jump_frame: i32 = -1;
    let mut trace = AasTrace::default();

    let mut n: i32 = 0;
    while n < params.maxframes {
        let swimming_now = swimming(world, org);
        let gravity = if swimming_now {
            settings.watergravity
        } else {
            settings.gravity
        };
        // Gravity at the START of the frame (be_aas_move.c:551).
        // QUIRK: the 0.1 factor is hardcoded, so at frametime
        // 0.1 this is gravity*0.01 per frame; it does not scale
        // as frametime^2 for other frame times.
        frame_test_vel[2] -= gravity * 0.1 * frametime;
        if onground || swimming_now {
            let friction = if swimming_now {
                settings.waterfriction
            } else {
                settings.friction
            };
            frame_test_vel = scale(frame_test_vel, 1.0 / frametime);
            apply_friction(&mut frame_test_vel, friction, settings.stopspeed, frametime);
            frame_test_vel = scale(frame_test_vel, frametime);
        }
        let mut crouch = false;
        if n < params.cmdframes {
            let mut maxvel = settings.maxwalkvelocity;
            let mut accelerate_rate = settings.airaccelerate;
            let mut wishdir = params.cmdmove;
            if onground {
                if params.cmdmove[2] < -300.0 {
                    crouch = true;
                    maxvel = settings.maxcrouchvelocity;
                }
                if !swimming_now && params.cmdmove[2] > 1.0 {
                    // Jump velocity minus one frame of gravity,
                    // +5 safety (be_aas_move.c:581). QUIRK: the
                    // +5 is in per-frame units, unscaled.
                    frame_test_vel[2] = phys_jumpvel - gravity * 0.1 * frametime + 5.0;
                    jump_frame = n;
                    accelerate_rate = settings.airaccelerate;
                } else {
                    accelerate_rate = settings.walkaccelerate;
                }
            }
            if swimming_now {
                maxvel = settings.maxswimvelocity;
                accelerate_rate = settings.swimaccelerate;
            } else {
                wishdir[2] = 0.0;
            }
            let mut wishspeed = normalize(&mut wishdir);
            if wishspeed > maxvel {
                wishspeed = maxvel;
            }
            frame_test_vel = scale(frame_test_vel, 1.0 / frametime);
            accelerate(
                &mut frame_test_vel,
                frametime,
                wishdir,
                wishspeed,
                accelerate_rate,
            );
            frame_test_vel = scale(frame_test_vel, frametime);
        }
        if crouch {
            presencetype = PRESENCE_CROUCH;
        } else if presencetype == PRESENCE_CROUCH
            && world.point_presence_type(org) & PRESENCE_NORMAL != 0
        {
            presencetype = PRESENCE_NORMAL;
        }

        let lastorg = org;
        let mut left_test_vel = frame_test_vel;
        let mut j = 0;
        // Move linearly during one frame, resolving collisions
        // (be_aas_move.c:643-880).
        loop {
            let end = add(org, left_test_vel);
            trace = world.trace_client_bbox(org, end, presencetype, params.entnum);

            if params.stopevent
                & (SE_ENTERAREA | SE_TOUCHJUMPPAD | SE_TOUCHTELEPORTER | SE_TOUCHCLUSTERPORTAL)
                != 0
            {
                for (area, point) in world.trace_areas(org, trace.endpos, 20) {
                    if params.stopevent & SE_ENTERAREA != 0 && area == params.stopareanum {
                        return Some(stop_move(
                            point,
                            area,
                            scale(frame_test_vel, 1.0 / frametime),
                            trace,
                            presencetype,
                            SE_ENTERAREA,
                            0,
                            n,
                            frametime,
                        ));
                    }
                    // Jumppad touch is ignored on the first frame
                    // (be_aas_move.c:682).
                    if params.stopevent & SE_TOUCHJUMPPAD != 0
                        && n != 0
                        && world.area_contents(area) & AREACONTENTS_JUMPPAD != 0
                    {
                        return Some(stop_move(
                            point,
                            area,
                            scale(frame_test_vel, 1.0 / frametime),
                            trace,
                            presencetype,
                            SE_TOUCHJUMPPAD,
                            0,
                            n,
                            frametime,
                        ));
                    }
                    if params.stopevent & SE_TOUCHTELEPORTER != 0
                        && world.area_contents(area) & AREACONTENTS_TELEPORTER != 0
                    {
                        return Some(stop_move(
                            point,
                            area,
                            scale(frame_test_vel, 1.0 / frametime),
                            trace,
                            presencetype,
                            SE_TOUCHTELEPORTER,
                            0,
                            n,
                            frametime,
                        ));
                    }
                    if params.stopevent & SE_TOUCHCLUSTERPORTAL != 0
                        && world.area_contents(area) & AREACONTENTS_CLUSTERPORTAL != 0
                    {
                        return Some(stop_move(
                            point,
                            area,
                            scale(frame_test_vel, 1.0 / frametime),
                            trace,
                            presencetype,
                            SE_TOUCHCLUSTERPORTAL,
                            0,
                            n,
                            frametime,
                        ));
                    }
                }
            }

            let trace_endpos = trace.endpos;
            if params.stopevent & SE_HITBOUNDINGBOX != 0
                && clip_to_bbox(&mut trace, org, trace_endpos, presencetype, mins, maxs)
            {
                let endpos = trace.endpos;
                return Some(stop_move(
                    endpos,
                    world.point_area_num(endpos),
                    scale(frame_test_vel, 1.0 / frametime),
                    trace,
                    presencetype,
                    SE_HITBOUNDINGBOX,
                    0,
                    n,
                    frametime,
                ));
            }

            org = trace.endpos;
            if trace.fraction < 1.0 {
                let plane_normal = world.plane_normal(trace.planenum);
                if params.stopevent & SE_HITGROUNDAREA != 0
                    && dot(plane_normal, [0.0, 0.0, 1.0]) > settings.maxsteepness
                {
                    let mut start = org;
                    start[2] += 0.5;
                    if world.point_area_num(start) == params.stopareanum {
                        return Some(stop_move(
                            start,
                            params.stopareanum,
                            scale(frame_test_vel, 1.0 / frametime),
                            trace,
                            presencetype,
                            SE_HITGROUNDAREA,
                            0,
                            n,
                            frametime,
                        ));
                    }
                }
                // Step-up: vertical plane, not just after a jump
                // (be_aas_move.c:768).
                let mut step = false;
                if plane_normal[2] == 0.0 && (jump_frame < 0 || n - jump_frame > 2) {
                    let mut start = [
                        org[0] - 0.25 * plane_normal[0],
                        org[1] - 0.25 * plane_normal[1],
                        org[2] - 0.25 * plane_normal[2],
                    ];
                    let stepend = start;
                    start[2] += settings.maxstep;
                    let steptrace =
                        world.trace_client_bbox(start, stepend, presencetype, params.entnum);
                    if !steptrace.startsolid {
                        let plane2_normal = world.plane_normal(steptrace.planenum);
                        if dot(plane2_normal, [0.0, 0.0, 1.0]) > settings.maxsteepness {
                            left_test_vel = [
                                end[0] - steptrace.endpos[0],
                                end[1] - steptrace.endpos[1],
                                0.0,
                            ];
                            frame_test_vel[2] = 0.0;
                            // Only z is raised; x/y stay at the
                            // wall contact (be_aas_move.c:802).
                            org[2] = steptrace.endpos[2];
                            step = true;
                        }
                    }
                }
                if !step {
                    // Project remaining and next-frame velocity
                    // into the hit plane (be_aas_move.c:812-820).
                    left_test_vel = project_into_plane(left_test_vel, plane_normal);
                    let old_frame_test_vel = frame_test_vel;
                    frame_test_vel = project_into_plane(frame_test_vel, plane_normal);
                    if dot(plane_normal, [0.0, 0.0, 1.0]) > settings.maxsteepness {
                        onground = true;
                    }
                    if params.stopevent & SE_HITGROUNDDAMAGE != 0 {
                        let mut delta = 0.0f32;
                        if old_frame_test_vel[2] < 0.0
                            && frame_test_vel[2] > old_frame_test_vel[2]
                            && !onground
                        {
                            delta = old_frame_test_vel[2];
                        } else if onground {
                            delta = frame_test_vel[2] - old_frame_test_vel[2];
                        }
                        if delta != 0.0 {
                            // QUIRK: *10 assumes frametime 0.1
                            // (be_aas_move.c:844-845); swimming
                            // cancels fall damage entirely.
                            delta *= 10.0;
                            delta = delta * delta * 0.0001;
                            if swimming_now {
                                delta = 0.0;
                            }
                            if delta > 40.0 {
                                // QUIRK (C bug, preserved): this
                                // one stop event copies the
                                // per-frame displacement as
                                // velocity, unscaled by
                                // 1/frametime (be_aas_move.c:861,
                                // contrast e.g. :676).
                                return Some(stop_move(
                                    org,
                                    world.point_area_num(org),
                                    frame_test_vel,
                                    trace,
                                    presencetype,
                                    SE_HITGROUNDDAMAGE,
                                    0,
                                    n,
                                    frametime,
                                ));
                            }
                        }
                    }
                }
            }
            j += 1;
            if j > 20 {
                return None;
            }
            if trace.fraction >= 1.0 {
                break;
            }
        }

        // Liquid entry, only while not rising fast: per-frame
        // z <= 10, i.e. 100 u/s at frametime 0.1
        // (be_aas_move.c:883).
        if frame_test_vel[2] <= 10.0 {
            let mut feet = org;
            feet[2] -= 22.0;
            let pc = world.point_contents(feet);
            let mut event = SE_NONE;
            if pc & CONTENTS_LAVA != 0 {
                event |= SE_ENTERLAVA;
            }
            if pc & CONTENTS_SLIME != 0 {
                event |= SE_ENTERSLIME;
            }
            if pc & CONTENTS_WATER != 0 {
                event |= SE_ENTERWATER;
            }
            let areanum = world.point_area_num(org);
            let area_contents = world.area_contents(areanum);
            if area_contents & AREACONTENTS_LAVA != 0 {
                event |= SE_ENTERLAVA;
            }
            if area_contents & AREACONTENTS_SLIME != 0 {
                event |= SE_ENTERSLIME;
            }
            if area_contents & AREACONTENTS_WATER != 0 {
                event |= SE_ENTERWATER;
            }
            if event & params.stopevent != 0 {
                return Some(stop_move(
                    org,
                    areanum,
                    scale(frame_test_vel, 1.0 / frametime),
                    trace,
                    presencetype,
                    event & params.stopevent,
                    pc,
                    n,
                    frametime,
                ));
            }
        }

        onground = on_ground(world, settings, org, presencetype, params.entnum);
        if onground {
            if params.stopevent & SE_HITGROUND != 0 {
                return Some(stop_move(
                    org,
                    world.point_area_num(org),
                    scale(frame_test_vel, 1.0 / frametime),
                    trace,
                    presencetype,
                    SE_HITGROUND,
                    0,
                    n,
                    frametime,
                ));
            }
        } else if params.stopevent & SE_LEAVEGROUND != 0 {
            return Some(stop_move(
                org,
                world.point_area_num(org),
                scale(frame_test_vel, 1.0 / frametime),
                trace,
                presencetype,
                SE_LEAVEGROUND,
                0,
                n,
                frametime,
            ));
        } else if params.stopevent & SE_GAP != 0 {
            // QUIRK: the else-if chain means SE_GAP is never
            // checked when SE_LEAVEGROUND is also requested
            // (be_aas_move.c:927-931).
            let start = org;
            let mut end = start;
            end[2] -= 48.0 + settings.maxbarrier;
            let gaptrace = world.trace_client_bbox(start, end, PRESENCE_CROUCH, -1);
            if !gaptrace.startsolid
                && gaptrace.endpos[2] < org[2] - settings.maxstep - 1.0
                && world.point_contents(end) & CONTENTS_WATER == 0
            {
                return Some(stop_move(
                    lastorg,
                    world.point_area_num(lastorg),
                    scale(frame_test_vel, 1.0 / frametime),
                    trace,
                    presencetype,
                    SE_GAP,
                    0,
                    n,
                    frametime,
                ));
            }
        }
        n += 1;
    }

    // Ran out of frames (be_aas_move.c:968-979). `n` here equals
    // maxframes (or 0 when maxframes <= 0), as in C.
    Some(ClientMove {
        endpos: org,
        endarea: world.point_area_num(org),
        velocity: scale(frame_test_vel, 1.0 / frametime),
        trace,
        presencetype,
        stopevent: SE_NONE,
        endcontents: 0,
        time: n as f32 * frametime,
        frames: n,
    })
}

fn scale(v: Vec3, s: f32) -> Vec3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `VectorMA(v, -DotProduct(v, normal), normal, v)`
/// (be_aas_move.c:813-814).
fn project_into_plane(v: Vec3, normal: Vec3) -> Vec3 {
    let d = dot(v, normal);
    [
        v[0] - d * normal[0],
        v[1] - d * normal[1],
        v[2] - d * normal[2],
    ]
}

#[allow(clippy::too_many_arguments)]
fn stop_move(
    endpos: Vec3,
    endarea: i32,
    velocity: Vec3,
    trace: AasTrace,
    presencetype: i32,
    stopevent: i32,
    endcontents: i32,
    frame: i32,
    frametime: f32,
) -> ClientMove {
    ClientMove {
        endpos,
        endarea,
        velocity,
        trace,
        presencetype,
        stopevent,
        endcontents,
        time: frame as f32 * frametime,
        frames: frame,
    }
}

/// `AAS_PredictClientMovement` (be_aas_move.c:983-999): prediction
/// without a bounding-box stop.
/// NOTE: C passes uninitialized `mins`/`maxs` (be_aas_move.c:995);
/// they are only read under `SE_HITBOUNDINGBOX`, so requesting
/// that event through this wrapper is undefined in C. Here it
/// deterministically clips against a zero box at the origin.
pub fn predict_client_movement<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    params: &PredictParams,
) -> Option<ClientMove> {
    client_movement_prediction(world, settings, params, [0.0; 3], [0.0; 3])
}

/// `AAS_ClientMovementHitBBox` (be_aas_move.c:1003-1020):
/// prediction stopping at `SE_HITBOUNDINGBOX` for `mins`/`maxs`.
pub fn client_movement_hit_bbox<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    params: &PredictParams,
    mins: Vec3,
    maxs: Vec3,
) -> Option<ClientMove> {
    let mut params = *params;
    params.stopevent = SE_HITBOUNDINGBOX;
    params.stopareanum = 0;
    client_movement_prediction(world, settings, &params, mins, maxs)
}

/// `AAS_JumpReachRunStart` (be_aas_move.c:256-288): where a run
/// starting at `reach_start` away from `reach_end` ends up after
/// 2 predicted frames at cmdmove 400; falls back to the start
/// (raised 1) if the run would enter slime/lava or take fall
/// damage.
pub fn jump_reach_run_start<W: MovementWorld>(
    world: &W,
    settings: &PhysSettings,
    reach_start: Vec3,
    reach_end: Vec3,
) -> Vec3 {
    let mut hordir = [
        reach_start[0] - reach_end[0],
        reach_start[1] - reach_end[1],
        0.0,
    ];
    normalize(&mut hordir);
    let mut start = reach_start;
    start[2] += 1.0;
    let cmdmove = scale(hordir, 400.0);
    let params = PredictParams {
        entnum: -1,
        origin: start,
        presencetype: PRESENCE_NORMAL,
        onground: true,
        velocity: [0.0; 3],
        cmdmove,
        cmdframes: 1,
        maxframes: 2,
        frametime: 0.1,
        stopevent: SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE | SE_GAP,
        stopareanum: 0,
    };
    match predict_client_movement(world, settings, &params) {
        Some(mv) => {
            if mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE) != 0 {
                start
            } else {
                mv.endpos
            }
        }
        // C reads move.endpos even on qfalse (zeroed struct);
        // the bail-out cannot trigger on a 2-frame run in
        // practice. Fall back to start.
        None => start,
    }
}

// ---------------------------------------------------------------------------
// be_ai_move.c prediction checks
// ---------------------------------------------------------------------------

/// `BotCheckBarrierJump` (be_ai_move.c:1046-1089): is there a
/// barrier ahead, higher than a step but no higher than
/// `sv_maxbarrier`, that the bot should jump onto? Returns the
/// normalized horizontal direction to move in. The C side effects
/// on success — `EA_Jump`, `EA_Move(hordir, speed)`,
/// `MFL_BARRIERJUMP` (be_ai_move.c:1084-1086) — are the caller's,
/// keeping this module free of the EA accumulator.
///
/// Uses the `sv_*` libvars, not `phys_*` (see [`AiMoveLibVars`]).
pub fn check_barrier_jump<W: MovementWorld>(
    world: &W,
    libvars: &AiMoveLibVars,
    origin: Vec3,
    entitynum: i32,
    thinktime: f32,
    dir: Vec3,
    speed: f32,
) -> Option<Vec3> {
    let mut end = origin;
    end[2] += libvars.sv_maxbarrier;
    // Trace right up (be_ai_move.c:1054).
    let trace = world.trace_client_bbox(origin, end, PRESENCE_NORMAL, entitynum);
    if trace.startsolid {
        return None;
    }
    // Very low ceiling: cannot jump up to a barrier
    // (be_ai_move.c:1058).
    if trace.endpos[2] - origin[2] < libvars.sv_maxstep {
        return None;
    }
    let mut hordir = [dir[0], dir[1], 0.0];
    normalize(&mut hordir);
    // Half a thinktime of travel ahead, at the ceiling height
    // (be_ai_move.c:1064-1067).
    let mut end = [
        origin[0] + thinktime * speed * 0.5 * hordir[0],
        origin[1] + thinktime * speed * 0.5 * hordir[1],
        origin[2] + thinktime * speed * 0.5 * hordir[2],
    ];
    let start = trace.endpos;
    end[2] = trace.endpos[2];
    let trace = world.trace_client_bbox(start, end, PRESENCE_NORMAL, entitynum);
    if trace.startsolid {
        return None;
    }
    // Trace down to the origin height (be_ai_move.c:1074-1077).
    let start = trace.endpos;
    let mut end = trace.endpos;
    end[2] = origin[2];
    let trace = world.trace_client_bbox(start, end, PRESENCE_NORMAL, entitynum);
    if trace.startsolid {
        return None;
    }
    if trace.fraction >= 1.0 {
        return None; // no obstacle at all
    }
    if trace.endpos[2] - origin[2] < libvars.sv_maxstep {
        return None; // steppable, no jump needed
    }
    Some(hordir)
}

/// `BotGapDistance` (be_ai_move.c:996-1039): distance ahead
/// (8..=100 in steps of 8) at which the floor drops more than a
/// step, 0 for no gap, 1 when the initial drop trace finds no
/// floor within 60 (be_ai_move.c:1011). Water at the gap bottom
/// cancels the gap. `hordir` is assumed normalized by the caller.
pub fn gap_distance<W: MovementWorld>(
    world: &W,
    libvars: &AiMoveLibVars,
    origin: Vec3,
    hordir: Vec3,
    entnum: i32,
) -> f32 {
    // Floor height under the bot, enabling fluid stair descent
    // (be_ai_move.c:1005-1013).
    let mut end = origin;
    end[2] -= 60.0;
    let trace = world.trace_client_bbox(origin, end, PRESENCE_CROUCH, entnum);
    if trace.fraction >= 1.0 {
        return 1.0;
    }
    let mut startz = trace.endpos[2] + 1.0;
    let mut dist = 8;
    while dist <= 100 {
        let mut start = [
            origin[0] + dist as f32 * hordir[0],
            origin[1] + dist as f32 * hordir[1],
            origin[2] + dist as f32 * hordir[2],
        ];
        start[2] = startz + 24.0;
        let mut end = start;
        end[2] -= 48.0 + libvars.sv_maxbarrier;
        let trace = world.trace_client_bbox(start, end, PRESENCE_CROUCH, entnum);
        if !trace.startsolid {
            if trace.endpos[2] < startz - libvars.sv_maxstep - 8.0 {
                let mut below = trace.endpos;
                below[2] -= 20.0;
                if world.point_contents(below) & CONTENTS_WATER != 0 {
                    break;
                }
                return dist as f32;
            }
            startz = trace.endpos[2];
        }
        dist += 8;
    }
    0.0
}

/// `BotAirControl` (be_ai_move.c:1660-1690): simulate the fall
/// in 0.1s steps (50 max) and compute the air-control direction
/// and speed to land on `goal`. Returns `(possible, dir, speed)`;
/// on failure dir is zero and speed 400 (be_ai_move.c:1687-1689).
/// Used by jumppad finish travel (be_ai_move.c:2895).
/// QUIRK: speed is `13 * dist` with dist capped at 32, so it can
/// reach 416, above the EA move cap of 400 (be_ai_move.c:1680).
pub fn air_control(
    libvars: &AiMoveLibVars,
    origin: Vec3,
    velocity: Vec3,
    goal: Vec3,
) -> (bool, Vec3, f32) {
    let mut org = origin;
    let mut vel = scale(velocity, 0.1);
    for _ in 0..50 {
        vel[2] -= libvars.sv_gravity * 0.01;
        if vel[2] < 0.0 && org[2] + vel[2] < goal[2] {
            vel = scale(vel, (goal[2] - org[2]) / vel[2]);
            org = add(org, vel);
            let mut dir = [goal[0] - org[0], goal[1] - org[1], goal[2] - org[2]];
            let mut dist = normalize(&mut dir);
            if dist > 32.0 {
                dist = 32.0;
            }
            let speed = 400.0 - (400.0 - 13.0 * dist);
            return (true, dir, speed);
        }
        org = add(org, vel);
    }
    (false, [0.0; 3], 400.0)
}

/// Direction `BotSwimInDirection` feeds `EA_Move`
/// (be_ai_move.c:1096-1104): the normalized direction, z kept.
pub fn swim_direction(dir: Vec3) -> Vec3 {
    let mut normdir = dir;
    normalize(&mut normdir);
    normdir
}

/// Directions `BotTravel_Ladder` computes (be_ai_move.c:1959-2007):
/// normalized direction to the reachability end, and the view
/// direction with z tripled before `Vector2Angles`
/// (be_ai_move.c:1980-1983). The EA actions themselves
/// (`EA_Move(origin, 0)`, `EA_MoveForward`) are M3.
pub fn ladder_travel_directions(reach_end: Vec3, origin: Vec3) -> (Vec3, Vec3) {
    let mut dir = [
        reach_end[0] - origin[0],
        reach_end[1] - origin[1],
        reach_end[2] - origin[2],
    ];
    normalize(&mut dir);
    let viewdir = [dir[0], dir[1], 3.0 * dir[2]];
    (dir, viewdir)
}

/// Direction `BotTravel_JumpPad` feeds `EA_Move(hordir, 400)`
/// (be_ai_move.c:2864-2880).
/// QUIRK: unlike most travel code, `hordir` is NOT normalized
/// here (be_ai_move.c:2870-2878); `EA_Move` caps speed, not the
/// direction, so the bot's move vector scales with distance.
pub fn jumppad_travel_direction(reach_start: Vec3, origin: Vec3) -> Vec3 {
    [reach_start[0] - origin[0], reach_start[1] - origin[1], 0.0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::VecDeque;
    use alloc::vec;
    use core::cell::RefCell;

    /// Fake AAS world: flat floor at origin-height `floor_z`
    /// (optionally dropping past `cliff_x`), plus scripted traces
    /// and configurable query answers. Expected values below are
    /// hand-derived from the C formulas cited per test.
    struct FakeWorld {
        floor_z: f32,
        cliff: Option<(f32, f32)>, // (x threshold, floor_z beyond)
        contents: i32,
        contents_below: Option<(f32, i32)>, // (z threshold, bits)
        area_num: i32,
        area_points: Vec<(Vec3, i32)>,
        area_contents_map: Vec<(i32, i32)>,
        area_flags: i32,
        area_presence: i32,
        plane_normals: Vec<(i32, Vec3)>,
        scripted: RefCell<VecDeque<AasTrace>>,
        recorded: RefCell<Vec<(Vec3, Vec3, i32, i32)>>,
        trace_areas_queue: RefCell<VecDeque<Vec<(i32, Vec3)>>>,
        ladder: Vec<LadderFace>,
        bsp_endpos: Option<Vec3>,
        bsp_startsolid: bool,
        bsp_recorded: RefCell<Vec<(Vec3, Vec3, i32, i32)>>,
    }

    impl FakeWorld {
        fn flat() -> Self {
            Self {
                floor_z: 24.0,
                cliff: None,
                contents: 0,
                contents_below: None,
                area_num: 1,
                area_points: Vec::new(),
                area_contents_map: Vec::new(),
                area_flags: 0,
                area_presence: PRESENCE_NORMAL,
                plane_normals: vec![(1, [0.0, 0.0, 1.0]), (2, [-1.0, 0.0, 0.0])],
                scripted: RefCell::new(VecDeque::new()),
                recorded: RefCell::new(Vec::new()),
                trace_areas_queue: RefCell::new(VecDeque::new()),
                ladder: Vec::new(),
                bsp_endpos: None,
                bsp_startsolid: false,
                bsp_recorded: RefCell::new(Vec::new()),
            }
        }
        fn script(&self, traces: Vec<AasTrace>) {
            *self.scripted.borrow_mut() = traces.into();
        }
        fn ground_z_at(&self, x: f32) -> f32 {
            match self.cliff {
                Some((threshold, beyond)) if x >= threshold => beyond,
                _ => self.floor_z,
            }
        }
    }

    impl MovementWorld for FakeWorld {
        fn trace_client_bbox(
            &self,
            start: Vec3,
            end: Vec3,
            presencetype: i32,
            passent: i32,
        ) -> AasTrace {
            self.recorded
                .borrow_mut()
                .push((start, end, presencetype, passent));
            if let Some(trace) = self.scripted.borrow_mut().pop_front() {
                return trace;
            }
            let gz = self.ground_z_at(end[0]);
            if start[2] >= gz && end[2] < gz {
                let fraction = (start[2] - gz) / (start[2] - end[2]);
                AasTrace {
                    startsolid: false,
                    fraction,
                    endpos: [
                        start[0] + (end[0] - start[0]) * fraction,
                        start[1] + (end[1] - start[1]) * fraction,
                        gz,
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
            start: Vec3,
            _mins: Option<Vec3>,
            _maxs: Option<Vec3>,
            end: Vec3,
            passent: i32,
            contents: i32,
        ) -> BspTrace {
            self.bsp_recorded
                .borrow_mut()
                .push((start, end, passent, contents));
            BspTrace {
                startsolid: self.bsp_startsolid,
                fraction: if self.bsp_endpos.is_some() { 0.5 } else { 1.0 },
                endpos: self.bsp_endpos.unwrap_or(end),
            }
        }
        fn point_contents(&self, point: Vec3) -> i32 {
            match self.contents_below {
                Some((threshold, bits)) if point[2] < threshold => bits,
                Some(_) => 0,
                None => self.contents,
            }
        }
        fn point_area_num(&self, point: Vec3) -> i32 {
            for (p, area) in &self.area_points {
                if *p == point {
                    return *area;
                }
            }
            self.area_num
        }
        fn area_contents(&self, areanum: i32) -> i32 {
            self.area_contents_map
                .iter()
                .find(|(a, _)| *a == areanum)
                .map(|(_, c)| *c)
                .unwrap_or(0)
        }
        fn area_flags(&self, _areanum: i32) -> i32 {
            self.area_flags
        }
        fn area_presence_type(&self, _areanum: i32) -> i32 {
            self.area_presence
        }
        fn plane_normal(&self, planenum: i32) -> Vec3 {
            self.plane_normals
                .iter()
                .find(|(n, _)| *n == planenum)
                .map(|(_, v)| *v)
                .unwrap_or([0.0, 0.0, 1.0])
        }
        fn trace_areas(&self, _start: Vec3, _end: Vec3, _maxareas: i32) -> Vec<(i32, Vec3)> {
            self.trace_areas_queue
                .borrow_mut()
                .pop_front()
                .unwrap_or_default()
        }
        fn ladder_faces(&self, _areanum: i32, _origin: Vec3) -> Vec<LadderFace> {
            self.ladder.clone()
        }
    }

    fn near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected {expected}, got {actual}"
        );
    }
    fn vec_near(actual: Vec3, expected: Vec3) {
        for i in 0..3 {
            near(actual[i], expected[i]);
        }
    }
    fn params(cmdmove: Vec3, cmdframes: i32, maxframes: i32, stopevent: i32) -> PredictParams {
        PredictParams {
            entnum: 1,
            origin: [0.0, 0.0, 24.0],
            presencetype: PRESENCE_NORMAL,
            onground: true,
            velocity: [0.0; 3],
            cmdmove,
            cmdframes,
            maxframes,
            frametime: 0.1,
            stopevent,
            stopareanum: 0,
        }
    }

    #[test]
    fn phys_defaults_match_libvars() {
        // be_aas_move.c:76-97
        let s = PhysSettings::DEFAULT;
        assert_eq!(s.gravity_direction, [0.0, 0.0, -1.0]);
        assert_eq!(
            [
                s.friction,
                s.stopspeed,
                s.gravity,
                s.waterfriction,
                s.watergravity,
                s.maxvelocity,
                s.maxwalkvelocity,
                s.maxcrouchvelocity,
                s.maxswimvelocity,
                s.walkaccelerate,
                s.airaccelerate,
                s.swimaccelerate,
                s.maxstep,
                s.maxsteepness,
                s.maxwaterjump,
                s.maxbarrier,
                s.jumpvel,
                s.falldelta5,
                s.falldelta10,
            ],
            [
                6.0, 100.0, 800.0, 1.0, 400.0, 320.0, 320.0, 100.0, 150.0, 10.0, 1.0, 4.0, 19.0,
                0.7, 18.0, 33.0, 270.0, 40.0, 60.0
            ]
        );
        // be_ai_move.c:3528-3530: deliberately different values.
        let l = AiMoveLibVars::DEFAULT;
        assert_eq!(
            [l.sv_maxstep, l.sv_maxbarrier, l.sv_gravity],
            [18.0, 32.0, 800.0]
        );
    }

    #[test]
    fn accelerate_q2_style() {
        // be_aas_move.c:364-385. Air accel 1: accelspeed =
        // 1*0.1*320 = 32.
        let mut vel = [0.0, 0.0, 0.0];
        accelerate(&mut vel, 0.1, [1.0, 0.0, 0.0], 320.0, 1.0);
        vec_near(vel, [32.0, 0.0, 0.0]);
        // Walk accel 10 would give 320 but addspeed caps at
        // 320-300 = 20.
        let mut vel = [300.0, 0.0, 0.0];
        accelerate(&mut vel, 0.1, [1.0, 0.0, 0.0], 320.0, 10.0);
        vec_near(vel, [320.0, 0.0, 0.0]);
        // Already at wishspeed along wishdir: no change, even
        // with perpendicular velocity.
        let mut vel = [320.0, 50.0, 0.0];
        accelerate(&mut vel, 0.1, [1.0, 0.0, 0.0], 320.0, 10.0);
        vec_near(vel, [320.0, 50.0, 0.0]);
    }

    #[test]
    fn apply_friction_horizontal_only() {
        // be_aas_move.c:391-412. 320 - 0.1*320*6 = 128; z kept.
        let mut vel = [320.0, 0.0, 50.0];
        apply_friction(&mut vel, 6.0, 100.0, 0.1);
        vec_near(vel, [128.0, 0.0, 50.0]);
        // Below stopspeed: control=100, 50-0.1*100*6 < 0 -> stop.
        let mut vel = [50.0, 0.0, 0.0];
        apply_friction(&mut vel, 6.0, 100.0, 0.1);
        vec_near(vel, [0.0, 0.0, 0.0]);
        // Water friction 1: 200 - 0.1*200*1 = 180.
        let mut vel = [200.0, 0.0, 0.0];
        apply_friction(&mut vel, 1.0, 100.0, 0.1);
        vec_near(vel, [180.0, 0.0, 0.0]);
        // Diagonal: speed 500, newspeed 500-300=200, ratio 0.4.
        let mut vel = [300.0, 400.0, 0.0];
        apply_friction(&mut vel, 6.0, 100.0, 0.1);
        vec_near(vel, [120.0, 160.0, 0.0]);
    }

    #[test]
    fn horizontal_velocity_for_jump_cases() {
        // be_aas_move.c:1051-1090. zvel 270: maxjump =
        // 400*(270/800)^2 = 45.5625, t = 0.3375, total 0.675,
        // 100/0.675 = 148.148...
        let s = PhysSettings::DEFAULT;
        let (ok, vel) = horizontal_velocity_for_jump(&s, 270.0, [0.0; 3], [100.0, 0.0, 0.0]);
        assert!(ok);
        near(vel, 148.148);
        // End above jump apex: impossible, velocity = maxvelocity.
        let (ok, vel) = horizontal_velocity_for_jump(&s, 270.0, [0.0; 3], [100.0, 0.0, 46.0]);
        assert!(!ok);
        near(vel, 320.0);
        // Too far: needed speed > 320.
        let (ok, vel) = horizontal_velocity_for_jump(&s, 270.0, [0.0; 3], [1000.0, 0.0, 0.0]);
        assert!(!ok);
        near(vel, 320.0);
        // Zero zvel, level end: zero-time guard (be_aas_move.c:1077).
        let (ok, vel) = horizontal_velocity_for_jump(&s, 0.0, [0.0; 3], [100.0, 0.0, 0.0]);
        assert!(!ok);
        near(vel, 320.0);
        // Straight up to apex height: no horizontal speed needed.
        let (ok, vel) = horizontal_velocity_for_jump(&s, 270.0, [0.0; 3], [0.0, 0.0, 45.5625]);
        assert!(ok);
        near(vel, 0.0);
    }

    #[test]
    fn weapon_jump_z_velocity_splash_coupling() {
        // be_aas_move.c:290-339. Origin z 24, impact at [0,-8,0]:
        // bbox center [0,0,28], dist sqrt(8^2+28^2)=29.120,
        // points=(120-14.560)/2=52.720, dir z=24/sqrt(640)=0.94868,
        // kvel z=1600*52.720/200*0.94868=400.116, +270 = 670.116.
        let mut world = FakeWorld::flat();
        world.bsp_endpos = Some([0.0, -8.0, 0.0]);
        let s = PhysSettings::DEFAULT;
        near(
            rocket_jump_z_velocity(&world, &s, [0.0, 0.0, 24.0]),
            670.116,
        );
        // Trace geometry: start = origin + 8z + forward*8 +
        // right*8 - 8z with forward [0,0,-1], right [0,-1,0]
        // => [0,-8,16]; end 500 further down; passent 1, solid.
        let recorded = world.bsp_recorded.borrow();
        vec_near(recorded[0].0, [0.0, -8.0, 16.0]);
        vec_near(recorded[0].1, [0.0, -8.0, -484.0]);
        assert_eq!(recorded[0].2, 1);
        assert_eq!(recorded[0].3, CONTENTS_SOLID);
        drop(recorded);
        // BFG passes 120 despite the 1000 comment: identical.
        near(bfg_jump_z_velocity(&world, &s, [0.0, 0.0, 24.0]), 670.116);
        // Impact far away: points clamp to 0, only jumpvel left.
        world.bsp_endpos = Some([0.0, -8.0, -1000.0]);
        near(rocket_jump_z_velocity(&world, &s, [0.0, 0.0, 24.0]), 270.0);
    }

    #[test]
    fn set_movedir_sentinels_and_angles() {
        // be_aas_move.c:235-253
        assert_eq!(set_movedir([0.0, -1.0, 0.0]), [0.0, 0.0, 1.0]);
        assert_eq!(set_movedir([0.0, -2.0, 0.0]), [0.0, 0.0, -1.0]);
        vec_near(set_movedir([0.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        vec_near(set_movedir([0.0, 90.0, 0.0]), [0.0, 1.0, 0.0]);
        vec_near(set_movedir([90.0, 0.0, 0.0]), [0.0, 0.0, -1.0]);
        vec_near(set_movedir([-90.0, 0.0, 0.0]), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn movement_math_bit_matches_pre_unification_formulas() {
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
        fn ref_sin_cos_deg(degrees: f32) -> (f32, f32) {
            let mut deg = degrees % 360.0;
            if deg > 180.0 {
                deg -= 360.0;
            } else if deg < -180.0 {
                deg += 360.0;
            }
            let x = deg * (core::f32::consts::PI / 180.0);
            let x2 = x * x;
            let sin = x
                * (1.0
                    + x2 * (-1.0 / 6.0
                        + x2 * (1.0 / 120.0
                            + x2 * (-1.0 / 5040.0
                                + x2 * (1.0 / 362880.0
                                    + x2 * (-1.0 / 39916800.0 + x2 * (1.0 / 6227020800.0)))))));
            let cos = 1.0
                + x2 * (-0.5
                    + x2 * (1.0 / 24.0
                        + x2 * (-1.0 / 720.0
                            + x2 * (1.0 / 40320.0
                                + x2 * (-1.0 / 3628800.0 + x2 * (1.0 / 479001600.0))))));
            (sin, cos)
        }
        fn ref_angle_vectors(angles: Vec3) -> (Vec3, Vec3) {
            let (sy, cy) = ref_sin_cos_deg(angles[1]);
            let (sp, cp) = ref_sin_cos_deg(angles[0]);
            let (sr, cr) = ref_sin_cos_deg(angles[2]);
            let forward = [cp * cy, cp * sy, -sp];
            let right = [-sr * sp * cy - cr * -sy, -sr * sp * sy - cr * cy, -sr * cp];
            (forward, right)
        }

        let angles = [
            -540.0f32, -270.0, -180.0, -135.25, -45.5, -0.0, 0.0, 17.3, 90.0, 179.9, 180.0, 247.8,
            360.0, 725.25,
        ];
        for &pitch in &angles {
            for &yaw in &angles {
                for &roll in &[-45.0f32, 0.0, 30.0, 180.0] {
                    let a = [pitch, yaw, roll];
                    let (gf, gr) = angle_vectors(a);
                    let (wf, wr) = ref_angle_vectors(a);
                    for axis in 0..3 {
                        assert_eq!(
                            gf[axis].to_bits(),
                            wf[axis].to_bits(),
                            "forward({a:?})[{axis}]"
                        );
                        assert_eq!(
                            gr[axis].to_bits(),
                            wr[axis].to_bits(),
                            "right({a:?})[{axis}]"
                        );
                    }
                }
            }
        }
        for i in -5i32..=1000 {
            let v = (i as f32) * 1.13;
            assert_eq!(sqrt(v).to_bits(), ref_sqrt(v).to_bits(), "sqrt({v})");
        }
    }

    #[test]
    fn presence_boxes() {
        // be_aas_sample.c:76-85
        assert_eq!(
            presence_type_bounding_box(PRESENCE_NORMAL),
            ([-15.0, -15.0, -24.0], [15.0, 15.0, 32.0])
        );
        assert_eq!(
            presence_type_bounding_box(PRESENCE_CROUCH),
            ([-15.0, -15.0, -24.0], [15.0, 15.0, 8.0])
        );
        // Unknown falls back to crouch.
        assert_eq!(
            presence_type_bounding_box(PRESENCE_NONE),
            presence_type_bounding_box(PRESENCE_CROUCH)
        );
    }

    #[test]
    fn clip_to_bbox_hit_miss_and_inside_quirk() {
        // be_aas_move.c:414-482. Entity mins/maxs ±16/32 expanded
        // by presence box => absmins [-31,-31,-56],
        // absmaxs [31,31,56].
        let mut trace = AasTrace::default();
        let hit = clip_to_bbox(
            &mut trace,
            [-100.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            PRESENCE_NORMAL,
            [-16.0, -16.0, -24.0],
            [16.0, 16.0, 32.0],
        );
        assert!(hit);
        near(trace.fraction, 0.345); // 69/200
        vec_near(trace.endpos, [-31.0, 0.0, 0.0]);
        // Both points beyond +y plane: early miss, but trace is
        // still rewritten (fraction 1, endpos = end).
        let mut trace = AasTrace {
            fraction: 0.25,
            ..AasTrace::default()
        };
        let hit = clip_to_bbox(
            &mut trace,
            [-100.0, 100.0, 0.0],
            [100.0, 100.0, 0.0],
            PRESENCE_NORMAL,
            [-16.0, -16.0, -24.0],
            [16.0, 16.0, 32.0],
        );
        assert!(!hit);
        near(trace.fraction, 1.0);
        vec_near(trace.endpos, [100.0, 100.0, 0.0]);
        // Start inside: negative-fraction "hit" at x=-31.
        let mut trace = AasTrace::default();
        let hit = clip_to_bbox(
            &mut trace,
            [0.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            PRESENCE_NORMAL,
            [-16.0, -16.0, -24.0],
            [16.0, 16.0, 32.0],
        );
        assert!(hit);
        near(trace.fraction, -0.31);
        vec_near(trace.endpos, [-31.0, 0.0, 0.0]);
    }

    #[test]
    fn swimming_and_on_ground() {
        let s = PhysSettings::DEFAULT;
        let mut world = FakeWorld::flat();
        world.contents_below = Some((30.0, CONTENTS_WATER));
        assert!(swimming(&world, [0.0, 0.0, 24.0])); // tests z-2
        assert!(!swimming(&world, [0.0, 0.0, 40.0]));
        world.contents_below = Some((30.0, CONTENTS_SLIME));
        assert!(swimming(&world, [0.0, 0.0, 24.0]));
        world.contents_below = Some((30.0, CONTENTS_SOLID));
        assert!(!swimming(&world, [0.0, 0.0, 24.0]));

        // Flat floor at origin height 24 (be_aas_move.c:185-207).
        let world = FakeWorld::flat();
        assert!(on_ground(&world, &s, [0.0, 0.0, 24.0], PRESENCE_NORMAL, 1));
        assert!(!on_ground(
            &world,
            &s,
            [0.0, 0.0, 100.0],
            PRESENCE_NORMAL,
            1
        ));
        // Steep plane (normal z 0.5 < 0.7): not ground.
        let mut world = FakeWorld::flat();
        world.plane_normals.push((3, [0.0, 0.0, 0.5]));
        world.script(vec![AasTrace {
            fraction: 0.5,
            endpos: [0.0, 0.0, 20.0],
            planenum: 3,
            ..AasTrace::default()
        }]);
        assert!(!on_ground(&world, &s, [0.0, 0.0, 24.0], PRESENCE_NORMAL, 1));
        // Exactly at steepness: ground here (reject is `<`).
        let mut world = FakeWorld::flat();
        world.plane_normals.push((3, [0.0, 0.0, 0.7]));
        world.script(vec![AasTrace {
            fraction: 0.5,
            endpos: [0.0, 0.0, 20.0],
            planenum: 3,
            ..AasTrace::default()
        }]);
        assert!(on_ground(&world, &s, [0.0, 0.0, 24.0], PRESENCE_NORMAL, 1));
        // Startsolid: not ground.
        let world = FakeWorld::flat();
        world.script(vec![AasTrace {
            startsolid: true,
            ..AasTrace::default()
        }]);
        assert!(!on_ground(&world, &s, [0.0, 0.0, 24.0], PRESENCE_NORMAL, 1));
    }

    #[test]
    fn against_ladder_probes_and_face_test() {
        // be_aas_move.c:123-176
        let origin = [10.0, 20.0, 24.0];
        let mut world = FakeWorld::flat();
        world.area_num = 0;
        // Only the third probe (+1,+1) finds an area.
        world.area_points = vec![([11.0, 21.0, 24.0], 5)];
        world.area_flags = AREA_LADDER;
        world.ladder = vec![LadderFace {
            faceflags: FACE_LADDER,
            plane_normal: [1.0, 0.0, 0.0],
            plane_dist: 12.0, // |10-12| = 2 < 3
            origin_inside: true,
        }];
        assert!(against_ladder(&world, origin));
        // Plane exactly 3 away: not against.
        world.ladder[0].plane_dist = 13.0;
        assert!(!against_ladder(&world, origin));
        world.ladder[0].plane_dist = 12.0;
        // Outside the face.
        world.ladder[0].origin_inside = false;
        assert!(!against_ladder(&world, origin));
        world.ladder[0].origin_inside = true;
        // Non-ladder face.
        world.ladder[0].faceflags = 0;
        assert!(!against_ladder(&world, origin));
        world.ladder[0].faceflags = FACE_LADDER;
        // Crouch-only area.
        world.area_presence = PRESENCE_CROUCH;
        assert!(!against_ladder(&world, origin));
        world.area_presence = PRESENCE_NORMAL;
        // Non-ladder area.
        world.area_flags = 0;
        assert!(!against_ladder(&world, origin));
        // No area at any probe.
        world.area_flags = AREA_LADDER;
        world.area_points.clear();
        assert!(!against_ladder(&world, origin));
    }

    #[test]
    fn drop_to_floor_cases() {
        // be_aas_move.c:56-67
        let mut world = FakeWorld::flat();
        world.bsp_endpos = Some([0.0, 0.0, 24.0]);
        assert_eq!(
            drop_to_floor(&world, [0.0, 0.0, 100.0], [-15.0; 3], [15.0; 3]),
            Some([0.0, 0.0, 24.0])
        );
        // Trace ends 100 below origin, passent 0, CONTENTS_SOLID.
        let recorded = world.bsp_recorded.borrow();
        vec_near(recorded[0].1, [0.0, 0.0, 0.0]);
        assert_eq!(recorded[0].2, 0);
        assert_eq!(recorded[0].3, CONTENTS_SOLID);
        drop(recorded);
        world.bsp_startsolid = true;
        assert_eq!(
            drop_to_floor(&world, [0.0, 0.0, 100.0], [-15.0; 3], [15.0; 3]),
            None
        );
    }

    #[test]
    fn predict_walk_two_frames_exact() {
        // be_aas_move.c:493-981, frametime 0.1, floor z=24.
        // Frame 0: gravity z -8/frame; walk accel to 320
        // (wishspeed capped from 400); displacement [32,0,-8]
        // from z 24.25 hits floor, slides to x=33.
        // Frame 1: friction 320->128, accel back to 320, slide
        // to x=65.
        let world = FakeWorld::flat();
        let s = PhysSettings::DEFAULT;
        let mv =
            predict_client_movement(&world, &s, &params([400.0, 0.0, 0.0], 2, 2, SE_NONE)).unwrap();
        vec_near(mv.endpos, [65.0, 0.0, 24.0]);
        vec_near(mv.velocity, [320.0, 0.0, 0.0]);
        assert_eq!(mv.stopevent, SE_NONE);
        assert_eq!(mv.frames, 2);
        near(mv.time, 0.2);
        assert_eq!(mv.presencetype, PRESENCE_NORMAL);
    }

    #[test]
    fn predict_jump_arc_exact() {
        // cmdmove z 400 > 1 jumps (be_aas_move.c:578-581):
        // frame z = 270*0.1 - 800*0.1*0.1 + 5 = 24, then gravity
        // -8/frame: z 24.25 -> 48.25 -> 64.25 -> 72.25.
        let world = FakeWorld::flat();
        let s = PhysSettings::DEFAULT;
        let mv =
            predict_client_movement(&world, &s, &params([0.0, 0.0, 400.0], 1, 3, SE_NONE)).unwrap();
        vec_near(mv.endpos, [0.0, 0.0, 72.25]);
        vec_near(mv.velocity, [0.0, 0.0, 80.0]);
        assert_eq!(mv.frames, 3);
    }

    #[test]
    fn predict_crouch_caps_speed_and_presence() {
        // cmdmove z -400 < -300 crouches (be_aas_move.c:570-574):
        // wishspeed capped at phys_maxcrouchvelocity 100.
        let world = FakeWorld::flat();
        let s = PhysSettings::DEFAULT;
        let mv = predict_client_movement(&world, &s, &params([400.0, 0.0, -400.0], 1, 1, SE_NONE))
            .unwrap();
        // Displacement [10,0,-8] from [0,0,24.25]: floor hit at
        // fraction 0.25/8, slide the remaining 10 => x 10.3125.
        vec_near(mv.endpos, [10.3125, 0.0, 24.0]);
        vec_near(mv.velocity, [100.0, 0.0, 0.0]);
        assert_eq!(mv.presencetype, PRESENCE_CROUCH);
    }

    #[test]
    fn predict_swim_water_gravity_and_stop() {
        // Swimming (be_aas_move.c:549-603): watergravity 400 =>
        // z -4/frame; swim accel 4, maxswimvelocity 150 =>
        // accelspeed 4*0.1*150 = 60. Liquid stop at frame 0.
        let mut world = FakeWorld::flat();
        world.floor_z = -1000.0;
        world.contents_below = Some((50.0, CONTENTS_WATER));
        let s = PhysSettings::DEFAULT;
        let mut p = params([400.0, 0.0, 0.0], 1, 5, SE_ENTERWATER);
        p.onground = false;
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        vec_near(mv.endpos, [6.0, 0.0, 20.25]);
        vec_near(mv.velocity, [60.0, 0.0, -40.0]);
        assert_eq!(mv.stopevent, SE_ENTERWATER);
        assert_eq!(mv.frames, 0);
        near(mv.time, 0.0);
        assert_eq!(mv.endcontents, CONTENTS_WATER);
    }

    #[test]
    fn predict_fall_damage_stop_unscaled_velocity() {
        // Falling at -1000 z: frame 1 displacement z -116 hits
        // floor, delta = 116, damage = (1160)^2*0.0001 = 134.56
        // > 40 (be_aas_move.c:838-868). Velocity in the result
        // is the per-frame displacement [10,0,0], NOT scaled by
        // 1/frametime (C bug at be_aas_move.c:861).
        let world = FakeWorld::flat();
        let s = PhysSettings::DEFAULT;
        let mut p = params([0.0; 3], 0, 5, SE_HITGROUNDDAMAGE);
        p.origin = [0.0, 0.0, 200.0];
        p.velocity = [100.0, 0.0, -1000.0];
        p.onground = false;
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        assert_eq!(mv.stopevent, SE_HITGROUNDDAMAGE);
        assert_eq!(mv.frames, 1);
        near(mv.endpos[2], 24.0);
        vec_near(mv.velocity, [10.0, 0.0, 0.0]);
        // Gentle fall: no damage stop, runs out of frames.
        p.velocity = [0.0, 0.0, -100.0];
        p.origin = [0.0, 0.0, 30.0];
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        assert_eq!(mv.stopevent, SE_NONE);
    }

    #[test]
    fn predict_gap_stop_returns_lastorg() {
        // Floor ends at x=50 (be_aas_move.c:931-960): walking
        // from x=40 leaves ground over the drop; gap trace finds
        // floor more than maxstep+1 below; endpos is lastorg.
        let mut world = FakeWorld::flat();
        world.cliff = Some((50.0, -1000.0));
        let s = PhysSettings::DEFAULT;
        let mut p = params([400.0, 0.0, 0.0], 1, 3, SE_GAP);
        p.origin = [40.0, 0.0, 24.0];
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        assert_eq!(mv.stopevent, SE_GAP);
        vec_near(mv.endpos, [40.0, 0.0, 24.25]);
        assert_eq!(mv.frames, 0);
        // With SE_LEAVEGROUND also set, the else-if chain reports
        // leave-ground instead and never checks the gap.
        p.stopevent = SE_GAP | SE_LEAVEGROUND;
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        assert_eq!(mv.stopevent, SE_LEAVEGROUND);
    }

    #[test]
    fn predict_jumppad_and_enterarea_stops() {
        // be_aas_move.c:663-730. Jumppad touch ignored frame 0,
        // stops frame 1 at the trace-areas entry point.
        let mut world = FakeWorld::flat();
        world.area_contents_map = vec![(9, AREACONTENTS_JUMPPAD)];
        // Trace-areas is queried on every collision iteration:
        // frame 0 floor hit + slide (jumppad ignored), frame 1
        // floor hit stops.
        *world.trace_areas_queue.borrow_mut() = vec![
            vec![(9, [10.0, 0.0, 24.0])],
            vec![(9, [20.0, 0.0, 24.0])],
            vec![(9, [40.0, 0.0, 24.0])],
        ]
        .into();
        let s = PhysSettings::DEFAULT;
        let mv = predict_client_movement(
            &world,
            &s,
            &params([400.0, 0.0, 0.0], 2, 5, SE_TOUCHJUMPPAD),
        )
        .unwrap();
        assert_eq!(mv.stopevent, SE_TOUCHJUMPPAD);
        assert_eq!(mv.frames, 1);
        vec_near(mv.endpos, [40.0, 0.0, 24.0]);
        assert_eq!(mv.endarea, 9);
        // Enter-area stop on frame 0.
        let world = FakeWorld::flat();
        *world.trace_areas_queue.borrow_mut() = vec![vec![(7, [5.0, 0.0, 24.0])]].into();
        let mut p = params([400.0, 0.0, 0.0], 1, 5, SE_ENTERAREA);
        p.stopareanum = 7;
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        assert_eq!(mv.stopevent, SE_ENTERAREA);
        assert_eq!(mv.frames, 0);
        vec_near(mv.endpos, [5.0, 0.0, 24.0]);
    }

    #[test]
    fn predict_step_up_over_wall() {
        // be_aas_move.c:768-806. Scripted: wall hit at
        // [16,0,20.25] (plane 2, normal [-1,0,0]), step trace
        // down from [16.25,0,39.25] lands z=36, remaining
        // displacement x = 32-16.25 = 15.75 at z=36.
        let world = FakeWorld::flat();
        world.script(vec![
            AasTrace {
                fraction: 0.5,
                endpos: [16.0, 0.0, 20.25],
                planenum: 2,
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 0.17,
                endpos: [16.25, 0.0, 36.0],
                planenum: 1,
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 1.0,
                endpos: [31.75, 0.0, 36.0],
                ..AasTrace::default()
            },
            // on_ground probe at frame end
            AasTrace {
                fraction: 0.0,
                endpos: [31.75, 0.0, 36.0],
                planenum: 1,
                ..AasTrace::default()
            },
        ]);
        let s = PhysSettings::DEFAULT;
        let mv =
            predict_client_movement(&world, &s, &params([400.0, 0.0, 0.0], 1, 1, SE_NONE)).unwrap();
        vec_near(mv.endpos, [31.75, 0.0, 36.0]);
        vec_near(mv.velocity, [320.0, 0.0, 0.0]);
        // Step trace geometry: start raised phys_maxstep (19)
        // above org-0.25*normal, end at org-0.25*normal.
        let recorded = world.recorded.borrow();
        vec_near(recorded[1].0, [16.25, 0.0, 39.25]);
        vec_near(recorded[1].1, [16.25, 0.0, 20.25]);
    }

    #[test]
    fn predict_wall_hit_just_after_jump_no_step() {
        // Jump frame: step-up suppressed for 2 frames after the
        // jump (be_aas_move.c:768); velocity projects into the
        // wall plane instead.
        let world = FakeWorld::flat();
        world.script(vec![
            AasTrace {
                fraction: 0.5,
                endpos: [16.0, 0.0, 36.25],
                planenum: 2,
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 1.0,
                endpos: [16.0, 0.0, 48.25],
                ..AasTrace::default()
            },
            // on_ground probe: no floor
            AasTrace {
                fraction: 1.0,
                endpos: [16.0, 0.0, 38.25],
                ..AasTrace::default()
            },
        ]);
        let s = PhysSettings::DEFAULT;
        let mv = predict_client_movement(&world, &s, &params([400.0, 0.0, 400.0], 1, 1, SE_NONE))
            .unwrap();
        vec_near(mv.endpos, [16.0, 0.0, 48.25]);
        vec_near(mv.velocity, [0.0, 0.0, 240.0]);
        // No step trace was issued: move, slide, on-ground probe.
        assert_eq!(world.recorded.borrow().len(), 3);
    }

    #[test]
    fn predict_hit_bounding_box() {
        // be_aas_move.c:1003-1020 + clip: entity box at
        // x 100..132 expanded by presence => absmins x = 85.
        // Falling at velocity x=320 (displacement 32/frame, z
        // gravity -8/frame accumulating): frame 2 segment
        // [64,0,0.25]->[96,0,-23.75] clips at fraction
        // 21/32 = 0.65625 => endpos [85,0,-15.5].
        let mut world = FakeWorld::flat();
        world.floor_z = -1000.0;
        let s = PhysSettings::DEFAULT;
        let mut p = params([0.0; 3], 0, 5, SE_NONE);
        p.velocity = [320.0, 0.0, 0.0];
        p.onground = false;
        let mv = client_movement_hit_bbox(&world, &s, &p, [100.0, -16.0, 0.0], [132.0, 16.0, 56.0])
            .unwrap();
        assert_eq!(mv.stopevent, SE_HITBOUNDINGBOX);
        assert_eq!(mv.frames, 2);
        vec_near(mv.endpos, [85.0, 0.0, -15.5]);
    }

    #[test]
    fn predict_frametime_default_and_zero_frames() {
        // frametime <= 0 becomes 0.1 (be_aas_move.c:519).
        let world = FakeWorld::flat();
        let s = PhysSettings::DEFAULT;
        let mut p = params([400.0, 0.0, 0.0], 1, 1, SE_NONE);
        p.frametime = 0.0;
        let mv = predict_client_movement(&world, &s, &p).unwrap();
        vec_near(mv.endpos, [33.0, 0.0, 24.0]);
        // maxframes 0: no movement, origin raised 0.25, frames 0.
        let mv =
            predict_client_movement(&world, &s, &params([400.0, 0.0, 0.0], 1, 0, SE_NONE)).unwrap();
        vec_near(mv.endpos, [0.0, 0.0, 24.25]);
        assert_eq!(mv.frames, 0);
        near(mv.time, 0.0);
    }

    #[test]
    fn jump_reach_run_start_runs_backward() {
        // be_aas_move.c:256-288: reach start [0,0,24], end
        // [100,0,24] => run direction -x at cmdmove 400, start
        // raised to z=25 (prediction org z=25.25), 1 cmd frame,
        // 2 predicted frames. Frame 0: displacement [-32,0,-8]
        // hits floor at x=-5, slides to -37. Frame 1 (no cmd):
        // friction 320->128, displacement -12.8 => x=-49.8.
        let world = FakeWorld::flat();
        let s = PhysSettings::DEFAULT;
        vec_near(
            jump_reach_run_start(&world, &s, [0.0, 0.0, 24.0], [100.0, 0.0, 24.0]),
            [-49.8, 0.0, 24.0],
        );
    }

    #[test]
    fn check_barrier_jump_traces() {
        // be_ai_move.c:1046-1089, sv_maxbarrier 32, sv_maxstep 18.
        let l = AiMoveLibVars::DEFAULT;
        let origin = [0.0, 0.0, 24.0];
        // Up trace to z=56, across to x=5 (thinktime*speed*0.5 =
        // 0.1*100*0.5), down onto barrier top z=44 (20 >= 18).
        let world = FakeWorld::flat();
        world.script(vec![
            AasTrace {
                fraction: 1.0,
                endpos: [0.0, 0.0, 56.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 1.0,
                endpos: [5.0, 0.0, 56.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 0.375,
                endpos: [5.0, 0.0, 44.0],
                ..AasTrace::default()
            },
        ]);
        let dir = check_barrier_jump(&world, &l, origin, 1, 0.1, [2.0, 0.0, 5.0], 100.0);
        assert_eq!(dir, Some([1.0, 0.0, 0.0]));
        let recorded = world.recorded.borrow();
        vec_near(recorded[0].1, [0.0, 0.0, 56.0]); // origin + sv_maxbarrier
        vec_near(recorded[1].0, [0.0, 0.0, 56.0]);
        vec_near(recorded[1].1, [5.0, 0.0, 56.0]);
        vec_near(recorded[2].1, [5.0, 0.0, 24.0]); // down to origin z
        drop(recorded);
        // Barrier top only 6 above origin: steppable, no jump.
        let world = FakeWorld::flat();
        world.script(vec![
            AasTrace {
                fraction: 1.0,
                endpos: [0.0, 0.0, 56.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 1.0,
                endpos: [5.0, 0.0, 56.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 0.8125,
                endpos: [5.0, 0.0, 30.0],
                ..AasTrace::default()
            },
        ]);
        assert_eq!(
            check_barrier_jump(&world, &l, origin, 1, 0.1, [1.0, 0.0, 0.0], 100.0),
            None
        );
        // Low ceiling: up trace rises only 16 < sv_maxstep 18.
        let world = FakeWorld::flat();
        world.script(vec![AasTrace {
            fraction: 0.5,
            endpos: [0.0, 0.0, 40.0],
            ..AasTrace::default()
        }]);
        assert_eq!(
            check_barrier_jump(&world, &l, origin, 1, 0.1, [1.0, 0.0, 0.0], 100.0),
            None
        );
        assert_eq!(world.recorded.borrow().len(), 1);
        // No obstacle: down trace hits nothing.
        let world = FakeWorld::flat();
        world.script(vec![
            AasTrace {
                fraction: 1.0,
                endpos: [0.0, 0.0, 56.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 1.0,
                endpos: [5.0, 0.0, 56.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 1.0,
                endpos: [5.0, 0.0, 24.0],
                ..AasTrace::default()
            },
        ]);
        assert_eq!(
            check_barrier_jump(&world, &l, origin, 1, 0.1, [1.0, 0.0, 0.0], 100.0),
            None
        );
    }

    #[test]
    fn gap_distance_scan() {
        // be_ai_move.c:996-1039. Floor probe: endpos z=24 =>
        // startz=25. dist 8: floor z=24, not < 25-18-8=-1,
        // startz=24. dist 16: floor z=-10 < 24-26=-2 => gap 16.
        let l = AiMoveLibVars::DEFAULT;
        let world = FakeWorld::flat();
        world.script(vec![
            AasTrace {
                fraction: 0.5,
                endpos: [0.0, 0.0, 24.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 0.5,
                endpos: [8.0, 0.0, 24.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 0.9,
                endpos: [16.0, 0.0, -10.0],
                ..AasTrace::default()
            },
        ]);
        near(
            gap_distance(&world, &l, [0.0, 0.0, 24.0], [1.0, 0.0, 0.0], 1),
            16.0,
        );
        let recorded = world.recorded.borrow();
        // Scan traces: start z = startz+24, end z -= 48+32.
        vec_near(recorded[1].0, [8.0, 0.0, 49.0]);
        vec_near(recorded[1].1, [8.0, 0.0, -31.0]);
        vec_near(recorded[2].0, [16.0, 0.0, 48.0]);
        assert_eq!(recorded[1].2, PRESENCE_CROUCH);
        drop(recorded);
        // Water below the gap cancels it (returns 0 after scan
        // breaks; remaining scripted traces unused).
        let mut world = FakeWorld::flat();
        world.contents = CONTENTS_WATER;
        world.script(vec![
            AasTrace {
                fraction: 0.5,
                endpos: [0.0, 0.0, 24.0],
                ..AasTrace::default()
            },
            AasTrace {
                fraction: 0.9,
                endpos: [8.0, 0.0, -10.0],
                ..AasTrace::default()
            },
        ]);
        near(
            gap_distance(&world, &l, [0.0, 0.0, 24.0], [1.0, 0.0, 0.0], 1),
            0.0,
        );
        // No floor within 60 below: returns 1.
        let world = FakeWorld::flat();
        world.script(vec![AasTrace {
            fraction: 1.0,
            endpos: [0.0, 0.0, -36.0],
            ..AasTrace::default()
        }]);
        near(
            gap_distance(&world, &l, [0.0, 0.0, 24.0], [1.0, 0.0, 0.0], 1),
            1.0,
        );
    }

    #[test]
    fn air_control_fall_simulation() {
        // be_ai_move.c:1660-1690. From rest, per-frame z vel
        // -8,-16,-24,-32 (org z -80), next -40 would cross goal
        // z=-100: scale 0.5, land [0,0,-100], dir to goal
        // [100,0,0] dist capped 32, speed 13*32 = 416.
        let l = AiMoveLibVars::DEFAULT;
        let (ok, dir, speed) = air_control(&l, [0.0; 3], [0.0; 3], [100.0, 0.0, -100.0]);
        assert!(ok);
        vec_near(dir, [1.0, 0.0, 0.0]);
        near(speed, 416.0);
        // Near goal: dist 10 => speed 130.
        let (ok, dir, speed) = air_control(&l, [0.0; 3], [0.0; 3], [10.0, 0.0, -100.0]);
        assert!(ok);
        vec_near(dir, [1.0, 0.0, 0.0]);
        near(speed, 130.0);
        // Still rising after 50 frames: failure outputs.
        let (ok, dir, speed) = air_control(&l, [0.0; 3], [0.0, 0.0, 10000.0], [100.0, 0.0, 0.0]);
        assert!(!ok);
        assert_eq!(dir, [0.0; 3]);
        near(speed, 400.0);
    }

    #[test]
    fn swim_ladder_jumppad_directions() {
        // be_ai_move.c:1096-1104: normalized, z kept.
        vec_near(swim_direction([3.0, 0.0, 4.0]), [0.6, 0.0, 0.8]);
        // be_ai_move.c:1978-1983: dir normalized, viewdir z *3.
        let (dir, viewdir) = ladder_travel_directions([0.0, 0.0, 124.0], [0.0, 0.0, 24.0]);
        vec_near(dir, [0.0, 0.0, 1.0]);
        vec_near(viewdir, [0.0, 0.0, 3.0]);
        // be_ai_move.c:2870-2878: NOT normalized.
        assert_eq!(
            jumppad_travel_direction([100.0, 50.0, 24.0], [0.0, 0.0, 24.0]),
            [100.0, 50.0, 0.0]
        );
    }
}
