//! Shared player movement for Rust QVM guests: the bg-shaped crate.
//!
//! Upstream Quake III compiles the same `bg_*` sources into both the
//! game module (authoritative movement) and the cgame module
//! (client prediction), with the world queries injected as callbacks
//! in `pmove_t` because the trap families differ: game traces whole
//! entities with `trap_Trace`, cgame traces clip models with
//! `trap_CM_BoxTrace` plus a per-entity loop (`CG_Trace` in
//! cg_predict.c). This crate is that shape for Rust guests. One
//! movement core, one [`World`] trait for the callbacks, and two
//! adapters ([`game_adapter`], [`cgame_adapter`]) that wire the
//! trait to each trap family. A game guest and a cgame guest that
//! both run [`pmove`] over the same usercmds and the same world get
//! bit-identical player states; `tests/parity.rs` pins that.
//!
//! Scope, honestly: this is the movement subset the push-cube toy
//! needs, extracted without behavior change from
//! `guest/pushcube-game` (itself a port of
//! `examples/push-cube/code/game/pushcube_game.c`). It is not a port
//! of `bg_pmove.c` (2068 lines), `bg_slidemove.c` (336), or
//! `bg_misc.c` (1610). `README.md` in this crate is the scope
//! ledger: what is in, what is excluded, and where the toy's
//! simplifications differ from upstream pmove. Growing toward
//! upstream is adding behaviors to this crate, never forking a
//! second copy into a guest.
//!
//! Zero dependencies. `sqrt` goes through the shared `sqrt` trap
//! symbol, the same one `qvm-runtime` math uses, declared here
//! directly so the crate does not depend on the runtime (host
//! tests stub the symbol). Sin/cos are the runtime's deterministic
//! polynomials, copied here for the same reason; the duplication
//! is flagged in the ledger. Whether trig should match
//! the `bg_lib` table bit for bit is an open campaign decision; the
//! [`Trig`] trait exists so the divergence can be measured (the
//! parity test does) without deciding it.

#![no_std]

// ------------------------------------------------------------ types
//
// Shared layouts crossing the trap boundary, mirrored from
// engine/code/qcommon/q_shared.h. These lived in pushcube-game's
// types.rs; they move here because both module families need the
// identical definitions, which is the whole point of bg code.
// Generating them from the C headers is separate M4 work; the
// assertions pin the layout the engine reads.

pub type Vec3 = [f32; 3];

pub const MAX_GENTITIES: usize = 1024;
pub const ENTITYNUM_NONE: i32 = (MAX_GENTITIES - 1) as i32;
pub const ENTITYNUM_WORLD: i32 = MAX_GENTITIES as i32 - 2;

pub const PITCH: usize = 0;
pub const YAW: usize = 1;
pub const ROLL: usize = 2;

// bg_public.h / surfaceflags.h
pub const PM_NORMAL: i32 = 0;
pub const CONTENTS_SOLID: i32 = 1;
pub const CONTENTS_PLAYERCLIP: i32 = 0x10000;
pub const CONTENTS_BODY: i32 = 0x2000000;
pub const MASK_PLAYERSOLID: i32 = CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY;
pub const SOLID_BMODEL: i32 = 0xffffff;

/// playerState_t, 468 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PlayerState {
    pub command_time: i32,
    pub pm_type: i32,
    pub bob_cycle: i32,
    pub pm_flags: i32,
    pub pm_time: i32,
    pub origin: Vec3,
    pub velocity: Vec3,
    pub weapon_time: i32,
    pub gravity: i32,
    pub speed: i32,
    pub delta_angles: [i32; 3],
    pub ground_entity_num: i32,
    pub legs_timer: i32,
    pub legs_anim: i32,
    pub torso_timer: i32,
    pub torso_anim: i32,
    pub movement_dir: i32,
    pub grapple_point: Vec3,
    pub e_flags: i32,
    pub event_sequence: i32,
    pub events: [i32; 2],
    pub event_parms: [i32; 2],
    pub external_event: i32,
    pub external_event_parm: i32,
    pub external_event_time: i32,
    pub client_num: i32,
    pub weapon: i32,
    pub weaponstate: i32,
    pub viewangles: Vec3,
    pub viewheight: i32,
    pub damage_event: i32,
    pub damage_yaw: i32,
    pub damage_pitch: i32,
    pub damage_count: i32,
    pub stats: [i32; 16],
    pub persistant: [i32; 16],
    pub powerups: [i32; 16],
    pub ammo: [i32; 16],
    pub generic1: i32,
    pub loop_sound: i32,
    pub jumppad_ent: i32,
    pub ping: i32,
    pub pmove_framecount: i32,
    pub jumppad_frame: i32,
    pub entity_event_sequence: i32,
}

/// usercmd_t, 24 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UserCmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forwardmove: i8,
    pub rightmove: i8,
    pub upmove: i8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CPlane {
    pub normal: Vec3,
    pub dist: f32,
    pub plane_type: u8,
    pub signbits: u8,
    pub pad: [u8; 2],
}

/// trace_t, 56 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Trace {
    pub allsolid: i32,
    pub startsolid: i32,
    pub fraction: f32,
    pub endpos: Vec3,
    pub plane: CPlane,
    pub surface_flags: i32,
    pub contents: i32,
    pub entity_num: i32,
}

const _: () = {
    assert!(core::mem::size_of::<PlayerState>() == 468);
    assert!(core::mem::size_of::<UserCmd>() == 24);
    assert!(core::mem::size_of::<Trace>() == 56);
    assert!(core::mem::offset_of!(PlayerState, origin) == 20);
    assert!(core::mem::offset_of!(PlayerState, velocity) == 32);
    assert!(core::mem::offset_of!(PlayerState, viewangles) == 152);
    assert!(core::mem::offset_of!(PlayerState, stats) == 184);
    assert!(core::mem::offset_of!(Trace, fraction) == 8);
    assert!(core::mem::offset_of!(Trace, entity_num) == 52);
};

// ------------------------------------------------------------- math

pub mod math {
    extern "C" {
        // The __qvm_ prefix is the translator convention for trap
        // symbols compiler-builtins would otherwise shadow; see
        // qvm-runtime. Resolves to the `sqrt` equ entry, present
        // in both the game and cgame syscall tables.
        #[link_name = "__qvm_sqrt"]
        fn sqrt(x: f32) -> f32;
    }

    /// IEEE sqrt through the shared trap symbol, so game and
    /// cgame guests get the host libm result bit for bit.
    pub fn sqrtf(x: f32) -> f32 {
        unsafe { sqrt(x) }
    }

    const PI: f32 = core::f32::consts::PI;
    const TWO_PI: f32 = core::f32::consts::TAU;
    const HALF_PI: f32 = core::f32::consts::FRAC_PI_2;

    fn reduce(x: f32) -> f32 {
        let mut r = x % TWO_PI;
        if r > PI {
            r -= TWO_PI;
        } else if r < -PI {
            r += TWO_PI;
        }
        r
    }

    /// Sine via a 7th-degree polynomial on [-pi/2, pi/2] with
    /// quadrant folding. Identical coefficients to
    /// `qvm_runtime::math::sinf`; see the crate docs for why the
    /// copy exists. Measured max error against true sine is about
    /// 1.6e-4 (the 7th-degree Taylor remainder at pi/2), not the
    /// 2e-6 the runtime docs claim; divergence from the bg_lib
    /// table is a separate, larger number (table quantization
    /// about 1.5e-3). Both are measured in tests/parity.rs and
    /// ledgered in README.md.
    pub fn sinf(x: f32) -> f32 {
        let mut r = reduce(x);
        if r > HALF_PI {
            r = PI - r;
        } else if r < -HALF_PI {
            r = -PI - r;
        }
        let r2 = r * r;
        r * (1.0 + r2 * (-1.0 / 6.0 + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0))))
    }

    pub fn cosf(x: f32) -> f32 {
        sinf(x + HALF_PI)
    }
}

/// Trig source for wish-direction computation. The default is the
/// runtime polynomial pair. The trait exists to measure divergence
/// against the bg_lib table in tests; it is not a runtime switch a
/// guest should flip casually, because game and cgame must agree.
pub trait Trig {
    fn sin(&self, x: f32) -> f32;
    fn cos(&self, x: f32) -> f32;
}

#[derive(Clone, Copy, Default)]
pub struct PolynomialTrig;

impl Trig for PolynomialTrig {
    fn sin(&self, x: f32) -> f32 {
        math::sinf(x)
    }
    fn cos(&self, x: f32) -> f32 {
        math::cosf(x)
    }
}

// -------------------------------------------------------------- vec

pub mod vec {
    use super::{math, Vec3};

    pub fn add(a: Vec3, b: Vec3) -> Vec3 {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }

    pub fn scale(a: Vec3, s: f32) -> Vec3 {
        [a[0] * s, a[1] * s, a[2] * s]
    }

    pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
        [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
    }

    pub fn dot(a: Vec3, b: Vec3) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    pub fn length(a: Vec3) -> f32 {
        math::sqrtf(dot(a, a))
    }

    /// VectorNormalize: returns the original length, with the C
    /// quirk that the returned value is len * (1/sqrt(len)) rather
    /// than sqrt(len). The two differ in the last ulp sometimes;
    /// wish speed inherits it, so it is behavior, kept verbatim.
    pub fn normalize(v: &mut Vec3) -> f32 {
        let mut len = dot(*v, *v);
        if len != 0.0 {
            let ilength = 1.0 / math::sqrtf(len);
            len *= ilength;
            *v = scale(*v, ilength);
        }
        len
    }
}

// ------------------------------------------------------------ world

/// What a slide-move collision did, as decided by the world owner.
/// `Clip` is the ordinary response: project the remaining motion
/// and the velocity off the hit plane. `Consumed` means the owner
/// handled the hit itself (the push-cube game shoving the cube)
/// and already adjusted `remaining`; the slide loop continues
/// without clipping. Prediction-side worlds return `Clip` always:
/// a cgame cannot authoritatively move the cube, so predicted
/// motion into a cube diverges from the game until the next
/// snapshot corrects it. That divergence is inherent to pushing,
/// and the parity test ledgers it separately from core parity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlideHit {
    Clip,
    Consumed,
}

/// The world queries movement needs, mirroring the `pmove_t`
/// callbacks in bg_public.h (`trace`, `pointcontents`) plus
/// `trap_SnapVector`, which upstream PmoveSingle calls on origin
/// and velocity. The push-cube subset never calls `point_contents`
/// or `snap_vector` (no water, no snapping in the toy); they are
/// in the trait so adapters wire the full callback surface now and
/// future behaviors (water level, snapping) land without changing
/// adapter shapes. Defaults are inert so a minimal world only
/// implements `trace`.
pub trait World {
    fn trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity_num: i32,
        content_mask: i32,
    ) -> Trace;

    fn point_contents(&mut self, _point: Vec3, _pass_entity_num: i32) -> i32 {
        0
    }

    fn snap_vector(&mut self, _v: &mut Vec3) {}

    fn slide_hit(&mut self, _entity_num: i32, _remaining: &mut Vec3) -> SlideHit {
        SlideHit::Clip
    }
}

// ----------------------------------------------------------- config

/// Movement tuning. Defaults are the push-cube constants, which are
/// the Quake III run values (speed 320, gravity 800, jump 270,
/// pm_accelerate 10, pm_airaccelerate 1, pm_friction 6). Upstream
/// reads speed and gravity from the playerState; the toy sets
/// `ps.speed`/`ps.gravity` at spawn but its movement reads the
/// constants, so this crate reads the config and preserves that.
/// A guest that wants per-player speed or gravity varies the
/// config per call; reading the ps fields is a ledger item, not a
/// silent change.
#[derive(Clone, Copy)]
pub struct MoveConfig {
    pub speed: f32,
    pub accel: f32,
    pub air_accel: f32,
    pub friction: f32,
    pub gravity: f32,
    pub jump_velocity: f32,
    pub mins: Vec3,
    pub maxs: Vec3,
}

pub const DEFAULT_SPEED: f32 = 320.0;
pub const DEFAULT_GRAVITY: f32 = 800.0;

impl MoveConfig {
    pub const PUSHCUBE: MoveConfig = MoveConfig {
        speed: DEFAULT_SPEED,
        accel: 10.0,
        air_accel: 1.0,
        friction: 6.0,
        gravity: DEFAULT_GRAVITY,
        jump_velocity: 270.0,
        mins: [-15.0, -15.0, -24.0],
        maxs: [15.0, 15.0, 32.0],
    };
}

impl Default for MoveConfig {
    fn default() -> Self {
        MoveConfig::PUSHCUBE
    }
}

// ------------------------------------------------------------ pmove

/// One movement invocation, shaped like `pmove_t`: state in/out,
/// command in, tracemask, bounding box via config, callbacks via
/// the world. `pass_entity_num` is the moving player, excluded
/// from its own traces.
pub struct Pmove<'a, W: World, T: Trig = PolynomialTrig> {
    pub ps: &'a mut PlayerState,
    pub cmd: UserCmd,
    pub tracemask: i32,
    pub pass_entity_num: i32,
    pub config: MoveConfig,
    pub trig: T,
    pub world: &'a mut W,
}

/// PM_UpdateViewAngles, toy subset: viewangles from the command
/// plus the spawn delta. Upstream also clamps pitch and handles
/// PMF_TIME_KNOCKBACK angles; neither exists in the toy.
pub fn update_view_angles(ps: &mut PlayerState, cmd: &UserCmd) {
    for i in 0..3 {
        ps.viewangles[i] = short2angle(cmd.angles[i] + ps.delta_angles[i]);
    }
}

pub fn angle2short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

pub fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

/// Run one usercmd worth of movement. Returns false when the
/// command carries no time (msec < 1) and nothing moved, matching
/// the toy's ClientThink early return; the caller decides whether
/// to sync entity state in that case.
///
/// Time handling is the toy's, not upstream Pmove's: msec is
/// capped at 100 (upstream caps the backlog at 1000 and chops into
/// 66 msec or pmove_msec pieces), then split into steps of at most
/// about 20 msec. `ps.command_time` advances to the command time
/// even when the cap discarded time. Game and cgame both calling
/// this function is what makes prediction exact; either side
/// chopping time differently breaks parity, so the chopping lives
/// here and only here.
pub fn pmove<W: World, T: Trig>(pm: &mut Pmove<W, T>) -> bool {
    let mut msec = pm.cmd.server_time - pm.ps.command_time;
    if msec < 1 {
        return false;
    }
    if msec > 100 {
        msec = 100;
    }
    pm.ps.command_time = pm.cmd.server_time;

    let steps = (msec + 19) / 20;
    let dt = (msec as f32 / 1000.0) / steps as f32;
    for _ in 0..steps {
        move_step(pm, dt);
    }
    true
}

fn move_step<W: World, T: Trig>(pm: &mut Pmove<W, T>, dt: f32) {
    let config = pm.config;
    let cmd = pm.cmd;
    let mut on_ground = pm.ps.ground_entity_num != ENTITYNUM_NONE;

    if on_ground {
        // PM_Friction, toy subset: horizontal only, no pm_stopspeed
        // floor, no water/spectator variants, no velocity snap to
        // zero at low speed. Friction applies before acceleration,
        // as in PM_WalkMove.
        let ps = &mut *pm.ps;
        let speed = math::sqrtf(ps.velocity[0] * ps.velocity[0] + ps.velocity[1] * ps.velocity[1]);
        if speed > 0.0 {
            let drop = speed * config.friction * dt;
            let scale = if speed - drop > 0.0 {
                (speed - drop) / speed
            } else {
                0.0
            };
            ps.velocity[0] *= scale;
            ps.velocity[1] *= scale;
        }
    }

    // Wish direction from yaw only. Upstream PM_AirMove/PM_WalkMove
    // build forward/right from full view angles and zero or keep
    // the z component per mode; the toy never pitches movement.
    let (forward, right) = angle_vectors_yaw(&pm.trig, pm.ps.viewangles[YAW]);
    let mut wish_dir = [
        forward[0] * cmd.forwardmove as f32 + right[0] * cmd.rightmove as f32,
        forward[1] * cmd.forwardmove as f32 + right[1] * cmd.rightmove as f32,
        0.0,
    ];
    let mut wish_speed = vec::normalize(&mut wish_dir) * (config.speed / 127.0);
    if wish_speed > config.speed {
        wish_speed = config.speed;
    }

    // PM_Accelerate, toy subset: no duck scale, no knockback
    // air-accelerate cap, wish speed already capped above instead
    // of PM_CmdScale scaling the axes.
    let accel = if on_ground { config.accel } else { config.air_accel };
    {
        let ps = &mut *pm.ps;
        let current_speed = vec::dot(ps.velocity, wish_dir);
        let add_speed = wish_speed - current_speed;
        if add_speed > 0.0 {
            let mut accel_speed = accel * dt * wish_speed;
            if accel_speed > add_speed {
                accel_speed = add_speed;
            }
            ps.velocity = vec::ma(ps.velocity, accel_speed, wish_dir);
        }
    }

    // PM_CheckJump plus gravity, toy subset: jump replaces the
    // gravity step entirely on the jump step, fall speed clamps at
    // -1000, no PMF_JUMP_HELD re-jump suppression (holding jump
    // bunny-hops), no water jump.
    if on_ground && cmd.upmove > 10 {
        pm.ps.velocity[2] = config.jump_velocity;
        pm.ps.ground_entity_num = ENTITYNUM_NONE;
        on_ground = false;
    } else {
        pm.ps.velocity[2] -= config.gravity * dt;
        if pm.ps.velocity[2] < -1000.0 {
            pm.ps.velocity[2] = -1000.0;
        }
    }
    let _ = on_ground;

    slide_move(pm, dt);

    // Ground state is re-derived after the move, not carried from
    // the slide: falling or resting re-checks one unit down,
    // rising clears it. Upstream PM_GroundTrace runs before the
    // move and categorizes position; the toy's order is behavior.
    if pm.ps.velocity[2] <= 0.0 {
        let origin = pm.ps.origin;
        let ground = ground_check(pm, origin);
        pm.ps.ground_entity_num = ground;
        if pm.ps.ground_entity_num != ENTITYNUM_NONE && pm.ps.velocity[2] < 0.0 {
            pm.ps.velocity[2] = 0.0;
        }
    } else {
        pm.ps.ground_entity_num = ENTITYNUM_NONE;
    }
}

/// AngleVectors for pitch=roll=0. The C guest gets sin/cos from the
/// bg_lib table through q_math.c AngleVectors; here the trig
/// source is explicit. Note the right vector sign: with pitch and
/// roll zero, upstream right is (sy, -cy, 0), which is what the
/// toy uses, so positive rightmove strafes right.
fn angle_vectors_yaw<T: Trig>(trig: &T, yaw_degrees: f32) -> (Vec3, Vec3) {
    let angle = yaw_degrees * (core::f32::consts::TAU / 360.0);
    let sy = trig.sin(angle);
    let cy = trig.cos(angle);
    ([cy, sy, 0.0], [sy, -cy, 0.0])
}

fn ground_check<W: World, T: Trig>(pm: &mut Pmove<W, T>, origin: Vec3) -> i32 {
    let mut end = origin;
    end[2] -= 1.0;
    let tr = pm.world.trace(
        origin,
        pm.config.mins,
        pm.config.maxs,
        end,
        pm.pass_entity_num,
        pm.tracemask,
    );
    if tr.fraction < 1.0 && tr.plane.normal[2] > 0.7 {
        tr.entity_num
    } else {
        ENTITYNUM_NONE
    }
}

/// PM_SlideMove, toy subset: up to four trace-and-clip iterations
/// over the remaining displacement, no step-up (PM_StepSlideMove),
/// no gravity half-step integration, no clipping-plane
/// accumulation or crease handling, overbounce exactly 1.0 (plain
/// projection). Two toy behaviors are load-bearing and kept
/// verbatim: starting solid teleports to the move end instead of
/// staying put, and the world owner gets first refusal on each
/// hit through `slide_hit` (cube pushing).
fn slide_move<W: World, T: Trig>(pm: &mut Pmove<W, T>, dt: f32) {
    let mut remaining = vec::scale(pm.ps.velocity, dt);

    for _ in 0..4 {
        if vec::length(remaining) < 0.001 {
            break;
        }
        let origin = pm.ps.origin;
        let end = vec::add(origin, remaining);
        let tr = pm.world.trace(
            origin,
            pm.config.mins,
            pm.config.maxs,
            end,
            pm.pass_entity_num,
            pm.tracemask,
        );

        if tr.startsolid != 0 || tr.allsolid != 0 {
            pm.ps.origin = end;
            break;
        }

        pm.ps.origin = tr.endpos;
        if tr.fraction >= 1.0 {
            break;
        }
        remaining = vec::scale(remaining, 1.0 - tr.fraction);

        if pm.world.slide_hit(tr.entity_num, &mut remaining) == SlideHit::Consumed {
            continue;
        }

        let into = vec::dot(remaining, tr.plane.normal);
        if into < 0.0 {
            remaining = vec::ma(remaining, -into, tr.plane.normal);
        }
        let into = vec::dot(pm.ps.velocity, tr.plane.normal);
        if into < 0.0 {
            pm.ps.velocity = vec::ma(pm.ps.velocity, -into, tr.plane.normal);
        }
        if tr.plane.normal[2] > 0.7 {
            pm.ps.ground_entity_num = tr.entity_num;
        }
    }
}

// --------------------------------------------------------- adapters
//
// Adapters are generic over trap function pointers with the exact
// generated-binding signatures, so the same code wires real guest
// traps in a module and stub traps in host tests. The generated
// bindings carry opaque struct aliases; the pointer types here use
// this crate's repr(C) Trace, which is the same layout, and guests
// cast at the wiring site (one cast per trap, in the open).

pub mod game_adapter {
    //! Game family: `trap_Trace` traces entities directly, pass
    //! entity and content mask included, so the adapter is a
    //! straight forwarding of the trait. Signatures from
    //! harness/checks/qvm-traps/generated/game_traps.rs.

    use super::{Trace, Vec3, World};

    pub type TraceFn = unsafe extern "C" fn(
        *mut Trace,
        *const f32,
        *const f32,
        *const f32,
        *const f32,
        i32,
        i32,
    );
    pub type PointContentsFn = unsafe extern "C" fn(*const f32, i32) -> i32;
    pub type SnapVectorFn = unsafe extern "C" fn(*mut f32);

    #[derive(Clone, Copy)]
    pub struct GameTraps {
        pub trace: TraceFn,
        pub point_contents: PointContentsFn,
        pub snap_vector: SnapVectorFn,
    }

    #[derive(Clone, Copy)]
    pub struct GameWorld {
        pub traps: GameTraps,
    }

    impl World for GameWorld {
        fn trace(
            &mut self,
            start: Vec3,
            mins: Vec3,
            maxs: Vec3,
            end: Vec3,
            pass_entity_num: i32,
            content_mask: i32,
        ) -> Trace {
            let mut result = Trace::default();
            unsafe {
                (self.traps.trace)(
                    &mut result,
                    start.as_ptr(),
                    mins.as_ptr(),
                    maxs.as_ptr(),
                    end.as_ptr(),
                    pass_entity_num,
                    content_mask,
                )
            };
            result
        }

        fn point_contents(&mut self, point: Vec3, pass_entity_num: i32) -> i32 {
            unsafe { (self.traps.point_contents)(point.as_ptr(), pass_entity_num) }
        }

        fn snap_vector(&mut self, v: &mut Vec3) {
            unsafe { (self.traps.snap_vector)(v.as_mut_ptr()) }
        }
    }
}

pub mod cgame_adapter {
    //! Cgame family: there is no entity trace. `trap_CM_BoxTrace`
    //! traces one clip model (0 is the world), and prediction
    //! composes world plus solid entities itself. This adapter is
    //! CG_Trace / CG_ClipMoveToEntities / CG_PointContents from
    //! cg_predict.c, reduced to the entity description a guest can
    //! build from a snapshot: entity number, clip model handle
    //! (inline brush model, or a temp box model the caller made
    //! from entity mins/maxs), origin, angles, contents.
    //!
    //! Semantic gaps against the game family, stated plainly:
    //! the caller owns the solid-entity list, so an entity the
    //! snapshot did not include cannot block prediction; contents
    //! filtering is the caller's list construction plus the mask
    //! passed to the CM traps, not the server's linked-entity
    //! contents test; and rotated brush models trace through
    //! transformed traces, which the game side gets from the
    //! engine's entity linking instead. Signatures from
    //! harness/checks/qvm-traps/generated/cgame_traps.rs. Note the
    //! argument order difference: CM traces take (start, end,
    //! mins, maxs), game traces take (start, mins, maxs, end).

    use super::{Trace, Vec3, World, ENTITYNUM_NONE, ENTITYNUM_WORLD};

    pub type BoxTraceFn = unsafe extern "C" fn(
        *mut Trace,
        *const f32,
        *const f32,
        *const f32,
        *const f32,
        i32,
        i32,
    );
    pub type TransformedBoxTraceFn = unsafe extern "C" fn(
        *mut Trace,
        *const f32,
        *const f32,
        *const f32,
        *const f32,
        i32,
        i32,
        *const f32,
        *const f32,
    );
    pub type PointContentsFn = unsafe extern "C" fn(*const f32, i32) -> i32;
    pub type TransformedPointContentsFn =
        unsafe extern "C" fn(*const f32, i32, *const f32, *const f32) -> i32;
    pub type SnapVectorFn = unsafe extern "C" fn(*mut f32);

    #[derive(Clone, Copy)]
    pub struct CgameTraps {
        pub box_trace: BoxTraceFn,
        pub transformed_box_trace: TransformedBoxTraceFn,
        pub point_contents: PointContentsFn,
        pub transformed_point_contents: TransformedPointContentsFn,
        pub snap_vector: SnapVectorFn,
    }

    /// One solid entity as prediction sees it. `contents` is the
    /// mask test the server side would apply through linked
    /// entities; upstream CG_ClipMoveToEntities instead tests
    /// entityState solid/contents fields per entity type. The
    /// caller fills this from snapshot state.
    #[derive(Clone, Copy)]
    pub struct ClipEntity {
        pub entity_num: i32,
        pub model: i32,
        pub origin: Vec3,
        pub angles: Vec3,
        pub contents: i32,
    }

    pub struct CgameWorld<'a> {
        pub traps: CgameTraps,
        pub entities: &'a [ClipEntity],
    }

    impl World for CgameWorld<'_> {
        fn trace(
            &mut self,
            start: Vec3,
            mins: Vec3,
            maxs: Vec3,
            end: Vec3,
            pass_entity_num: i32,
            content_mask: i32,
        ) -> Trace {
            // CG_Trace: world model first, entity number assigned
            // by the composer, not the trap.
            let mut result = Trace::default();
            unsafe {
                (self.traps.box_trace)(
                    &mut result,
                    start.as_ptr(),
                    end.as_ptr(),
                    mins.as_ptr(),
                    maxs.as_ptr(),
                    0,
                    content_mask,
                )
            };
            result.entity_num = if result.fraction != 1.0 {
                ENTITYNUM_WORLD
            } else {
                ENTITYNUM_NONE
            };

            // CG_ClipMoveToEntities: nearest hit wins, startsolid
            // accumulates, allsolid short-circuits.
            for ent in self.entities {
                if ent.entity_num == pass_entity_num {
                    continue;
                }
                if ent.contents & content_mask == 0 {
                    continue;
                }
                if ent.model == 0 {
                    continue;
                }
                let mut trace = Trace::default();
                unsafe {
                    (self.traps.transformed_box_trace)(
                        &mut trace,
                        start.as_ptr(),
                        end.as_ptr(),
                        mins.as_ptr(),
                        maxs.as_ptr(),
                        ent.model,
                        content_mask,
                        ent.origin.as_ptr(),
                        ent.angles.as_ptr(),
                    )
                };
                if trace.allsolid != 0 || trace.fraction < result.fraction {
                    trace.entity_num = ent.entity_num;
                    result = trace;
                } else if trace.startsolid != 0 {
                    result.startsolid = 1;
                }
                if result.allsolid != 0 {
                    return result;
                }
            }
            result
        }

        fn point_contents(&mut self, point: Vec3, pass_entity_num: i32) -> i32 {
            // CG_PointContents: world contents ORed with every
            // solid entity's transformed contents. Upstream skips
            // non-bmodel entities here; the caller's list is the
            // filter, same as trace.
            let mut contents =
                unsafe { (self.traps.point_contents)(point.as_ptr(), 0) };
            for ent in self.entities {
                if ent.entity_num == pass_entity_num || ent.model == 0 {
                    continue;
                }
                contents |= unsafe {
                    (self.traps.transformed_point_contents)(
                        point.as_ptr(),
                        ent.model,
                        ent.origin.as_ptr(),
                        ent.angles.as_ptr(),
                    )
                };
            }
            contents
        }

        fn snap_vector(&mut self, v: &mut Vec3) {
            unsafe { (self.traps.snap_vector)(v.as_mut_ptr()) }
        }
    }
}
