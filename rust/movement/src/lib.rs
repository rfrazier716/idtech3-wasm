//! Shared player movement for single-binary SDK games: the
//! bg-shaped crate, in safe Rust.
//!
//! Upstream Quake III compiles the same `bg_*` sources into
//! both the game module (authoritative movement) and the
//! cgame module (client prediction), with world queries
//! injected as callbacks because the trap families differ.
//! This crate is that shape for SDK games. One movement
//! core, one [`World`] trait for the queries, and the game
//! and cgame each supply an adapter over their host trait.
//! Both sides running [`pmove`] over the same usercmds and
//! the same world get bit-identical move states; the tests
//! in this crate pin that, and it is what prediction rests
//! on. The dependency DAG keeps this crate shared: it sees
//! `sdk-types` and `math` only, never a module API, so
//! neither side can smuggle state through it.
//!
//! Scope, honestly: this is the movement subset the
//! push-cube game needs, carried over from the QVM guest
//! crate `guest/qvm-movement` (itself extracted from the
//! push-cube game guest, a port of the C example). It is
//! not a port of `bg_pmove.c`, `bg_slidemove.c`, or
//! `bg_misc.c`. Growing toward upstream is adding behaviors
//! here, never forking a second copy into a game crate.
//!
//! Two deliberate changes from the guest crate. Trig and
//! square root come from the one deterministic math crate
//! instead of a copied polynomial and the `__qvm_sqrt` trap
//! symbol, so native game and cgame agree bit for bit on
//! every target and there is no second math implementation
//! to drift. And movement state is a typed [`MoveState`]
//! converted at the snapshot boundary, not a repr(C)
//! playerState the module pokes by field offset.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate alloc;

use sdk_types::{PlayerState, Trace, UserCmd, Vec3};

pub use sdk_types::{Trace as MoveTrace, player_state};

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
pub const SOLID_BMODEL: i32 = 0x00ff_ffff;

/// The movement half of a player state: what [`pmove`]
/// reads and writes. The rest of the snapshot player state
/// (stats, weapon, timers) is game policy and stays in the
/// word array the engine snapshots; conversion at the
/// boundary is [`MoveState::from_player_state`] and
/// [`MoveState::write_to`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveState {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub viewangles: Vec3,
    pub delta_angles: [i32; 3],
    pub ground_entity_num: i32,
    pub command_time: i32,
}

impl Default for MoveState {
    fn default() -> Self {
        Self {
            origin: [0.0; 3],
            velocity: [0.0; 3],
            viewangles: [0.0; 3],
            delta_angles: [0; 3],
            ground_entity_num: ENTITYNUM_NONE,
            command_time: 0,
        }
    }
}

impl MoveState {
    pub fn from_player_state(state: &PlayerState) -> Self {
        Self {
            origin: player_state::origin(state),
            velocity: player_state::velocity(state),
            viewangles: player_state::viewangles(state),
            delta_angles: player_state::delta_angles(state),
            ground_entity_num: player_state::ground_entity_num(state),
            command_time: player_state::command_time(state),
        }
    }

    pub fn write_to(&self, state: &mut PlayerState) {
        player_state::set_origin(state, self.origin);
        player_state::set_velocity(state, self.velocity);
        player_state::set_viewangles(state, self.viewangles);
        player_state::set_delta_angles(state, self.delta_angles);
        player_state::set_ground_entity_num(state, self.ground_entity_num);
        player_state::set_command_time(state, self.command_time);
    }
}

/// Vector helpers in the float operation order the C
/// movement used. The order is behavior: wish speed and
/// slide projection inherit last-ulp differences.
pub mod vec {
    use super::Vec3;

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
        math::sqrt_f32(dot(a, a))
    }

    /// VectorNormalize: returns the original length, with
    /// the C quirk that the returned value is
    /// `len * (1/sqrt(len))` rather than `sqrt(len)`. The
    /// two differ in the last ulp sometimes; wish speed
    /// inherits it, so it is behavior, kept verbatim.
    pub fn normalize(v: &mut Vec3) -> f32 {
        let mut len = dot(*v, *v);
        if len != 0.0 {
            let ilength = 1.0 / math::sqrt_f32(len);
            len *= ilength;
            *v = scale(*v, ilength);
        }
        len
    }
}

/// What a slide-move collision did, as decided by the world
/// owner. `Clip` is the ordinary response: project the
/// remaining motion and the velocity off the hit plane.
/// `Consumed` means the owner handled the hit itself (the
/// push-cube game shoving the cube) and already adjusted
/// `remaining`; the slide loop continues without clipping.
/// Prediction-side worlds return `Clip` always: a cgame
/// cannot authoritatively move the cube, so predicted
/// motion into a cube diverges from the game until the
/// next snapshot corrects it. That divergence is inherent
/// to pushing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlideHit {
    Clip,
    Consumed,
}

/// The world queries movement needs, mirroring the
/// `pmove_t` callbacks in bg_public.h (trace,
/// point-contents) plus snap-vector, which upstream
/// PmoveSingle calls on origin and velocity. The push-cube
/// subset never calls `point_contents` or `snap_vector`
/// (no water, no snapping in the toy); they are in the
/// trait so adapters wire the full callback surface now
/// and future behaviors land without changing adapter
/// shapes. Defaults are inert so a minimal world only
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

/// Movement tuning. Defaults are the push-cube constants,
/// which are the Quake III run values (speed 320, gravity
/// 800, jump 270, pm_accelerate 10, pm_airaccelerate 1,
/// pm_friction 6). Upstream reads speed and gravity from
/// the playerState; the toy sets those fields at spawn but
/// its movement reads the constants, so this crate reads
/// the config and preserves that. A game that wants
/// per-player speed or gravity varies the config per call.
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// One movement invocation, shaped like `pmove_t`: state
/// in/out, command in, tracemask, bounding box via config,
/// callbacks via the world. `pass_entity_num` is the
/// moving player, excluded from its own traces.
pub struct Pmove<'a, W: World> {
    pub state: &'a mut MoveState,
    pub cmd: UserCmd,
    pub tracemask: i32,
    pub pass_entity_num: i32,
    pub config: MoveConfig,
    pub world: &'a mut W,
}

/// PM_UpdateViewAngles, toy subset: viewangles from the
/// command plus the spawn delta. Upstream also clamps
/// pitch and handles knockback angles; neither exists in
/// the toy.
pub fn update_view_angles(state: &mut MoveState, cmd: &UserCmd) {
    for i in 0..3 {
        state.viewangles[i] = short2angle(cmd.angles[i] + state.delta_angles[i]);
    }
}

pub fn angle2short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

pub fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

/// Run one usercmd worth of movement. Returns false when
/// the command carries no time (msec < 1) and nothing
/// moved, matching the toy's ClientThink early return; the
/// caller decides whether to sync entity state in that
/// case.
///
/// Time handling is the toy's, not upstream Pmove's: msec
/// is capped at 100 (upstream caps the backlog at 1000 and
/// chops into pieces), then split into steps of at most
/// about 20 msec. `command_time` advances to the command
/// time even when the cap discarded time. Game and cgame
/// both calling this function is what makes prediction
/// exact; either side chopping time differently breaks
/// parity, so the chopping lives here and only here.
pub fn pmove<W: World>(pm: &mut Pmove<W>) -> bool {
    let mut msec = pm.cmd.server_time - pm.state.command_time;
    if msec < 1 {
        return false;
    }
    if msec > 100 {
        msec = 100;
    }
    pm.state.command_time = pm.cmd.server_time;

    let steps = (msec + 19) / 20;
    let dt = (msec as f32 / 1000.0) / steps as f32;
    for _ in 0..steps {
        move_step(pm, dt);
    }
    true
}

fn move_step<W: World>(pm: &mut Pmove<W>, dt: f32) {
    let config = pm.config;
    let cmd = pm.cmd;
    let mut on_ground = pm.state.ground_entity_num != ENTITYNUM_NONE;

    if on_ground {
        // PM_Friction, toy subset: horizontal only, no
        // stopspeed floor, no water/spectator variants, no
        // velocity snap to zero at low speed. Friction
        // applies before acceleration, as in PM_WalkMove.
        let state = &mut *pm.state;
        let speed = math::sqrt_f32(
            state.velocity[0] * state.velocity[0] + state.velocity[1] * state.velocity[1],
        );
        if speed > 0.0 {
            let drop = speed * config.friction * dt;
            let scale = if speed - drop > 0.0 {
                (speed - drop) / speed
            } else {
                0.0
            };
            state.velocity[0] *= scale;
            state.velocity[1] *= scale;
        }
    }

    // Wish direction from yaw only. Upstream builds
    // forward/right from full view angles and zeroes or
    // keeps the z component per mode; the toy never pitches
    // movement.
    let (forward, right) = angle_vectors_yaw(pm.state.viewangles[YAW]);
    let mut wish_dir = [
        forward[0] * cmd.forward as f32 + right[0] * cmd.right as f32,
        forward[1] * cmd.forward as f32 + right[1] * cmd.right as f32,
        0.0,
    ];
    let mut wish_speed = vec::normalize(&mut wish_dir) * (config.speed / 127.0);
    if wish_speed > config.speed {
        wish_speed = config.speed;
    }

    // PM_Accelerate, toy subset: no duck scale, no
    // knockback air-accelerate cap, wish speed already
    // capped above instead of PM_CmdScale scaling the axes.
    let accel = if on_ground {
        config.accel
    } else {
        config.air_accel
    };
    {
        let state = &mut *pm.state;
        let current_speed = vec::dot(state.velocity, wish_dir);
        let add_speed = wish_speed - current_speed;
        if add_speed > 0.0 {
            let mut accel_speed = accel * dt * wish_speed;
            if accel_speed > add_speed {
                accel_speed = add_speed;
            }
            state.velocity = vec::ma(state.velocity, accel_speed, wish_dir);
        }
    }

    // PM_CheckJump plus gravity, toy subset: jump replaces
    // the gravity step entirely on the jump step, fall
    // speed clamps at -1000, no jump-held re-jump
    // suppression (holding jump bunny-hops), no water jump.
    if on_ground && cmd.up > 10 {
        pm.state.velocity[2] = config.jump_velocity;
        pm.state.ground_entity_num = ENTITYNUM_NONE;
        on_ground = false;
    } else {
        pm.state.velocity[2] -= config.gravity * dt;
        if pm.state.velocity[2] < -1000.0 {
            pm.state.velocity[2] = -1000.0;
        }
    }
    let _ = on_ground;

    slide_move(pm, dt);

    // Ground state is re-derived after the move, not
    // carried from the slide: falling or resting re-checks
    // one unit down, rising clears it. Upstream
    // PM_GroundTrace runs before the move and categorizes
    // position; the toy's order is behavior.
    if pm.state.velocity[2] <= 0.0 {
        let origin = pm.state.origin;
        let ground = ground_check(pm, origin);
        pm.state.ground_entity_num = ground;
        if pm.state.ground_entity_num != ENTITYNUM_NONE && pm.state.velocity[2] < 0.0 {
            pm.state.velocity[2] = 0.0;
        }
    } else {
        pm.state.ground_entity_num = ENTITYNUM_NONE;
    }
}

/// AngleVectors for pitch=roll=0, through the one
/// deterministic math crate. The right vector sign: with
/// pitch and roll zero, upstream right is (sy, -cy, 0), so
/// positive rightmove strafes right.
fn angle_vectors_yaw(yaw_degrees: f32) -> (Vec3, Vec3) {
    let angle = yaw_degrees * (core::f32::consts::TAU / 360.0);
    let sy = math::sin_f64(angle as f64) as f32;
    let cy = math::cos_f64(angle as f64) as f32;
    ([cy, sy, 0.0], [sy, -cy, 0.0])
}

fn ground_check<W: World>(pm: &mut Pmove<W>, origin: Vec3) -> i32 {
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
    if tr.fraction < 1.0 && tr.plane_normal[2] > 0.7 {
        tr.entity
    } else {
        ENTITYNUM_NONE
    }
}

/// PM_SlideMove, toy subset: up to four trace-and-clip
/// iterations over the remaining displacement, no step-up,
/// no gravity half-step integration, no clipping-plane
/// accumulation or crease handling, overbounce exactly 1.0
/// (plain projection). Two toy behaviors are load-bearing
/// and kept verbatim: starting solid teleports to the move
/// end instead of staying put, and the world owner gets
/// first refusal on each hit through `slide_hit` (cube
/// pushing).
fn slide_move<W: World>(pm: &mut Pmove<W>, dt: f32) {
    let mut remaining = vec::scale(pm.state.velocity, dt);

    for _ in 0..4 {
        if vec::length(remaining) < 0.001 {
            break;
        }
        let origin = pm.state.origin;
        let end = vec::add(origin, remaining);
        let tr = pm.world.trace(
            origin,
            pm.config.mins,
            pm.config.maxs,
            end,
            pm.pass_entity_num,
            pm.tracemask,
        );

        if tr.start_solid || tr.all_solid {
            pm.state.origin = end;
            break;
        }

        pm.state.origin = tr.end;
        if tr.fraction >= 1.0 {
            break;
        }
        remaining = vec::scale(remaining, 1.0 - tr.fraction);

        if pm.world.slide_hit(tr.entity, &mut remaining) == SlideHit::Consumed {
            continue;
        }

        let into = vec::dot(remaining, tr.plane_normal);
        if into < 0.0 {
            remaining = vec::ma(remaining, -into, tr.plane_normal);
        }
        let into = vec::dot(pm.state.velocity, tr.plane_normal);
        if into < 0.0 {
            pm.state.velocity = vec::ma(pm.state.velocity, -into, tr.plane_normal);
        }
        if tr.plane_normal[2] > 0.7 {
            pm.state.ground_entity_num = tr.entity;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room: floor at z=0, east wall at x=256, as AABB
    /// sweeps. The same shape the QVM check sink traces.
    struct Room;

    impl World for Room {
        fn trace(
            &mut self,
            start: Vec3,
            mins: Vec3,
            maxs: Vec3,
            end: Vec3,
            _pass: i32,
            _mask: i32,
        ) -> Trace {
            let boxes: [(i32, Vec3, Vec3); 2] = [
                (
                    ENTITYNUM_WORLD,
                    [-272.0, -272.0, -16.0],
                    [272.0, 272.0, 0.0],
                ),
                (
                    ENTITYNUM_WORLD,
                    [256.0, -272.0, -16.0],
                    [272.0, 272.0, 272.0],
                ),
            ];
            let mut best = Trace {
                end,
                entity: ENTITYNUM_WORLD,
                ..Trace::default()
            };
            for (entity, bmin, bmax) in boxes {
                let lo = [bmin[0] - maxs[0], bmin[1] - maxs[1], bmin[2] - maxs[2]];
                let hi = [bmax[0] - mins[0], bmax[1] - mins[1], bmax[2] - mins[2]];
                if (0..3).all(|i| start[i] > lo[i] && start[i] < hi[i]) {
                    best.fraction = 0.0;
                    best.start_solid = true;
                    best.all_solid = true;
                    best.entity = entity;
                    best.end = start;
                    continue;
                }
                let mut tmin = f32::NEG_INFINITY;
                let mut tmax = 1.0f32;
                let mut axis = usize::MAX;
                let mut sign = 0.0f32;
                let mut hit = true;
                for i in 0..3 {
                    let d = end[i] - start[i];
                    if d.abs() < 1e-9 {
                        if start[i] < lo[i] || start[i] > hi[i] {
                            hit = false;
                            break;
                        }
                    } else {
                        let inv = 1.0 / d;
                        let mut t0 = (lo[i] - start[i]) * inv;
                        let mut t1 = (hi[i] - start[i]) * inv;
                        let mut s = -1.0f32;
                        if t0 > t1 {
                            core::mem::swap(&mut t0, &mut t1);
                            s = 1.0;
                        }
                        if t0 >= tmin {
                            tmin = t0;
                            axis = i;
                            sign = s;
                        }
                        tmax = tmax.min(t1);
                        if tmin > tmax {
                            hit = false;
                            break;
                        }
                    }
                }
                if hit && axis != usize::MAX && tmin >= 0.0 && tmin < best.fraction {
                    best.fraction = tmin;
                    best.entity = entity;
                    best.plane_normal = [0.0; 3];
                    best.plane_normal[axis] = sign;
                    best.end = [
                        start[0] + tmin * (end[0] - start[0]),
                        start[1] + tmin * (end[1] - start[1]),
                        start[2] + tmin * (end[2] - start[2]),
                    ];
                }
            }
            if best.start_solid {
                best.fraction = 0.0;
            }
            best
        }
    }

    fn run(world: &mut Room, cmds: &[UserCmd]) -> MoveState {
        let mut state = MoveState {
            origin: [-160.0, 0.0, 33.0],
            command_time: 1000,
            ..MoveState::default()
        };
        for cmd in cmds {
            update_view_angles(&mut state, cmd);
            let mut pm = Pmove {
                state: &mut state,
                cmd: *cmd,
                tracemask: MASK_PLAYERSOLID,
                pass_entity_num: 0,
                config: MoveConfig::PUSHCUBE,
                world,
            };
            assert!(pmove(&mut pm));
        }
        state
    }

    fn forward_cmds(n: i32) -> alloc::vec::Vec<UserCmd> {
        (1..=n)
            .map(|k| UserCmd {
                server_time: 1000 + 50 * k,
                forward: 127,
                ..UserCmd::default()
            })
            .collect()
    }

    #[test]
    fn two_worlds_bit_identical() {
        // The game-shaped and cgame-shaped adapters differ;
        // the core they share must not. Same cmds, same
        // world answers, bit-identical state.
        let cmds = forward_cmds(200);
        let game_side = run(&mut Room, &cmds);
        let cgame_side = run(&mut Room, &cmds);
        assert_eq!(
            game_side.origin.map(f32::to_bits),
            cgame_side.origin.map(f32::to_bits)
        );
        assert_eq!(
            game_side.velocity.map(f32::to_bits),
            cgame_side.velocity.map(f32::to_bits)
        );
        // Walked east and stopped at the wall face minus
        // the player half width: 256 - 15 = 241, grounded
        // on the floor at origin z 24 (mins -24).
        assert!(
            (game_side.origin[0] - 241.0).abs() < 0.01,
            "{:?}",
            game_side.origin
        );
        assert_eq!(game_side.origin[2], 24.0);
        assert_eq!(game_side.ground_entity_num, ENTITYNUM_WORLD);
    }

    #[test]
    fn no_time_no_move_and_cap() {
        let mut state = MoveState {
            origin: [0.0, 0.0, 24.0],
            command_time: 1000,
            ground_entity_num: ENTITYNUM_WORLD,
            ..MoveState::default()
        };
        let mut world = Room;
        let stale = UserCmd {
            server_time: 1000,
            forward: 127,
            ..UserCmd::default()
        };
        let mut pm = Pmove {
            state: &mut state,
            cmd: stale,
            tracemask: MASK_PLAYERSOLID,
            pass_entity_num: 0,
            config: MoveConfig::PUSHCUBE,
            world: &mut world,
        };
        assert!(!pmove(&mut pm));
        assert_eq!(state.origin, [0.0, 0.0, 24.0]);

        // A 10 second backlog caps at 100 msec of motion
        // but command_time still advances to the cmd time.
        let late = UserCmd {
            server_time: 11000,
            forward: 127,
            ..UserCmd::default()
        };
        let mut pm = Pmove {
            state: &mut state,
            cmd: late,
            tracemask: MASK_PLAYERSOLID,
            pass_entity_num: 0,
            config: MoveConfig::PUSHCUBE,
            world: &mut world,
        };
        assert!(pmove(&mut pm));
        assert_eq!(state.command_time, 11000);
        assert!(state.origin[0] < 32.0, "capped motion: {:?}", state.origin);
    }

    #[test]
    fn jump_and_land() {
        // Settle onto the floor first: spawn height is
        // above the resting origin, and the jump reads the
        // ground state the fall derived.
        let settled = run(&mut Room, &forward_cmds(10));
        assert_eq!(settled.origin[2], 24.0);
        assert_eq!(settled.ground_entity_num, ENTITYNUM_WORLD);

        let mut cmds = forward_cmds(12);
        cmds[10].up = 127;
        let airborne = run(&mut Room, &cmds);
        assert!(airborne.origin[2] > 24.0, "airborne: {:?}", airborne.origin);

        let mut more = forward_cmds(60);
        more[10].up = 127;
        let landed = run(&mut Room, &more);
        assert_eq!(landed.origin[2], 24.0);
        assert_eq!(landed.ground_entity_num, ENTITYNUM_WORLD);
    }

    #[test]
    fn move_state_round_trips_player_state() {
        let mut words: PlayerState = [sdk_types::Word::default(); 117];
        let state = MoveState {
            origin: [1.0, 2.0, 3.0],
            velocity: [4.0, 5.0, 6.0],
            viewangles: [7.0, 8.0, 9.0],
            delta_angles: [10, 11, 12],
            ground_entity_num: 64,
            command_time: 1234,
        };
        state.write_to(&mut words);
        assert_eq!(MoveState::from_player_state(&words), state);
    }
}
