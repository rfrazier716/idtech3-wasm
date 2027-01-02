//! Walking: the one movement routine the game runs. It sits in the
//! shared side because whoever moves a player must move it the same
//! way. Today only the server calls it; the prediction chapter adds
//! the client as a second caller of the same function over its own
//! copy of the state.
//!
//! The routine owns no collision and reads no wire words. The
//! caller hands it a [`UserCmd`] and a trace closure, and gets the
//! moved [`Mover`] back, plus a [`Moves`] naming what the command
//! did that the game may want to announce (a jump, a dodge).
//!
//! Besides walking and the ground jump it carries the game's
//! advanced movement: one jump in the air, a crouch that shrinks
//! the hull (and lifts the feet when taken in the air), and a dodge
//! on a double tap of a direction key. The rules are constants and
//! small functions below, each pinned by a unit test.

use contracts::{TraceResult, UserCmd, Vec3};
use movement::{
    AccelMode, Friction, GroundFriction, GroundParams, KinematicBody, MoveAxes, SliceLimits,
    StepParams,
};
pub use movement::{GroundState, Sweep};

use crate::{PLAYER_MAXS, PLAYER_MINS, cosf, sinf};

// ANCHOR: tuning
/// Movement tuning, in world units and seconds. The numbers are the
/// stock ones, so the range feels like the game the engine came from.
pub const SPEED: f32 = 320.0;
pub const GRAVITY: f32 = 800.0;
pub const JUMP_VELOCITY: f32 = 270.0;
pub const GROUND_ACCEL: f32 = 10.0;
pub const AIR_ACCEL: f32 = 1.0;
pub const FRICTION: f32 = 6.0;
pub const STOP_SPEED: f32 = 100.0;
/// The longest stretch of time one movement step covers. A command
/// that spans more is cut into steps of at most this long.
pub const SLICE_MS: i32 = 16;
/// Pitch clamp in angle shorts, about 87.9 degrees.
pub const PITCH_LIMIT: i16 = 16000;
// ANCHOR_END: tuning

// ANCHOR: advanced_tuning
/// Advanced movement tuning, in world units and seconds.
///
/// The air jump sets the upward speed to at least this much, so it
/// can never make a rising player slower.
pub const AIR_JUMP_VELOCITY: f32 = 230.0;
/// Jumps in the air before the player must touch the floor again.
pub const MAX_AIR_JUMPS: u8 = 1;
/// Two presses of one direction key count as a dodge when they come
/// within this many milliseconds of each other.
pub const DODGE_WINDOW_MS: i32 = 300;
/// The dodge replaces the horizontal velocity with this speed along
/// the tapped direction, and lifts the player at [`DODGE_LIFT`].
pub const DODGE_SPEED: f32 = 400.0;
pub const DODGE_LIFT: f32 = 200.0;
/// A dodge is not available again until this long after the last.
pub const DODGE_COOLDOWN_MS: i32 = 800;
/// A crouched player walks at this fraction of the walking speed.
pub const CROUCH_SCALE: f32 = 0.25;
/// Top of the crouched hull above the origin, and the eye height.
pub const CROUCH_MAXS_Z: f32 = 16.0;
pub const CROUCH_VIEW_HEIGHT: i32 = 12;
/// Crouching in the air pulls the feet up by this much.
pub const TUCK_LIFT: f32 = 16.0;
/// Speed a teleporter leaves the player at, along the exit's yaw.
pub const TELEPORT_SPEED: f32 = 400.0;
// ANCHOR_END: advanced_tuning

/// The contents a player's body is stopped by: solid world,
/// player clip, and other bodies (`MASK_PLAYERSOLID`).
pub const MASK_PLAYERSOLID: i32 = 1 | 0x10000 | 0x2000000;

// ANCHOR: mover
/// Everything the movement routine reads and writes for one
/// player. Plain data the caller owns: the server keeps one per
/// seat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mover {
    pub body: KinematicBody,
    pub ground: GroundState,
    /// The time, in the client's command clock, this state has been
    /// moved up to.
    pub command_time: i32,
    /// Added to a command's angle shorts to get the view angles.
    /// The server sets it at spawn so the player faces the
    /// spawn's yaw whatever the client's own angles were.
    pub delta_angles: [i32; 3],
    /// View angles in degrees, from the last command.
    pub view: Vec3,
    /// The advanced movement's memory between commands.
    pub extra: Extra,
}

/// The four directions a dodge can go, relative to the view yaw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Forward,
    Back,
    Left,
    Right,
}

impl Dir {
    const ALL: [Dir; 4] = [Dir::Forward, Dir::Back, Dir::Left, Dir::Right];
}

/// What the advanced movement remembers from one command to the next.
/// Everything here is decided by commands alone, so a second caller
/// running the same commands over its own copy reaches the same values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extra {
    /// Jumps taken in the air since the feet last touched the floor.
    pub air_jumps: u8,
    /// Whether the last command asked for a jump: holding the key is
    /// not a new press.
    pub jump_held: bool,
    /// The short hull is in use.
    pub crouched: bool,
    /// The feet were pulled up by [`TUCK_LIFT`] when the crouch began
    /// in the air; standing up in the air puts them back.
    pub tucked: bool,
    /// Command time each direction key was last pressed, and whether
    /// the last command had it down.
    pub last_press: [i32; 4],
    pub held: [bool; 4],
    /// No dodge before this command time.
    pub dodge_ready_at: i32,
}

/// "Never pressed": far enough back that no window reaches it.
const NEVER: i32 = i32::MIN / 2;

impl Default for Extra {
    fn default() -> Self {
        Self {
            air_jumps: 0,
            jump_held: false,
            crouched: false,
            tucked: false,
            last_press: [NEVER; 4],
            held: [false; 4],
            dodge_ready_at: NEVER,
        }
    }
}

/// What one command did, beyond moving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moves {
    /// Left the floor with a jump.
    pub jumped: bool,
    /// Jumped in the air.
    pub air_jumped: bool,
    /// Dodged, and which way.
    pub dodged: Option<Dir>,
    /// The stance changed: `Some(true)` crouched, `Some(false)` stood.
    pub stance: Option<bool>,
}
// ANCHOR_END: mover

impl Default for Mover {
    fn default() -> Self {
        Self::at([0.0; 3])
    }
}

impl Mover {
    /// A player standing still at `origin`, not yet on the ground
    /// as far as the routine knows: the first step finds out.
    pub fn at(origin: Vec3) -> Self {
        Self {
            body: KinematicBody {
                origin,
                velocity: [0.0; 3],
                mins: PLAYER_MINS,
                maxs: PLAYER_MAXS,
                up_normal: [0.0, 0.0, 1.0],
            },
            ground: GroundState::AIRBORNE,
            command_time: 0,
            delta_angles: [0; 3],
            view: [0.0; 3],
            extra: Extra::default(),
        }
    }

    /// The eye height above the origin for the current stance.
    pub fn view_height(&self) -> i32 {
        if self.extra.crouched {
            CROUCH_VIEW_HEIGHT
        } else {
            crate::VIEW_HEIGHT
        }
    }

    // ANCHOR: launch
    /// Throw the player with `velocity`, as a jump pad does: they
    /// are in the air from the next step on, and keep their one
    /// jump in the air.
    pub fn launch(&mut self, velocity: Vec3) {
        self.body.velocity = velocity;
        self.ground = GroundState::AIRBORNE;
    }

    /// Put the player at `origin` facing `yaw`, moving at
    /// [`TELEPORT_SPEED`] along it, as a teleporter does. `cmd` is
    /// the command being answered: the view is the command's angles
    /// plus `delta_angles`, so the offset is chosen to make the
    /// view come out at `yaw` with the head level.
    pub fn relocate(&mut self, cmd: &UserCmd, origin: Vec3, yaw: f32) {
        self.body.origin = origin;
        let (sy, cy) = (
            sinf(yaw * (core::f32::consts::TAU / 360.0)),
            cosf(yaw * (core::f32::consts::TAU / 360.0)),
        );
        self.body.velocity = [cy * TELEPORT_SPEED, sy * TELEPORT_SPEED, 0.0];
        self.ground = GroundState::AIRBORNE;
        self.delta_angles = [
            -cmd.angles[0],
            crate::angle2short(yaw) - cmd.angles[1],
            -cmd.angles[2],
        ];
        self.view = [0.0, yaw, 0.0];
        self.extra.tucked = false;
    }
    // ANCHOR_END: launch

    /// Adopt the player's first command: start the clock there and
    /// choose `delta_angles` so the view comes out at `yaw`.
    pub fn begin(&mut self, cmd: &UserCmd, yaw: f32) {
        self.delta_angles = [
            -cmd.angles[0],
            crate::angle2short(yaw) - cmd.angles[1],
            -cmd.angles[2],
        ];
        self.command_time = cmd.server_time;
        self.view = [0.0, yaw, 0.0];
    }
}

// ANCHOR: stance
/// Whether the hull fits at `origin`: a sweep that does not move
/// and finds the box inside nothing solid.
fn hull_fits<T, E>(origin: Vec3, mins: Vec3, maxs: Vec3, trace: &mut T) -> Result<bool, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    let hit = trace(Sweep {
        start: origin,
        end: origin,
        mins,
        maxs,
    })?;
    Ok(!hit.all_solid && !hit.start_solid)
}

/// Crouch or stand. Crouching always works and shrinks the hull from
/// the top; taken in the air it also lifts the origin by
/// [`TUCK_LIFT`] so the head stays where it was and the feet come
/// up, if there is room for the lifted hull. Standing needs room for
/// the tall hull, and after a tuck in the air it drops the origin
/// back first, so crouching and standing repeatedly gains nothing.
fn set_stance<T, E>(mover: &mut Mover, want_crouch: bool, trace: &mut T) -> Result<Option<bool>, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    if want_crouch == mover.extra.crouched {
        return Ok(None);
    }
    let airborne = !mover.ground.on_ground;
    let body = &mut mover.body;
    if want_crouch {
        body.maxs[2] = CROUCH_MAXS_Z;
        mover.extra.crouched = true;
        if airborne {
            let lifted = [body.origin[0], body.origin[1], body.origin[2] + TUCK_LIFT];
            if hull_fits(lifted, body.mins, body.maxs, trace)? {
                body.origin = lifted;
                mover.extra.tucked = true;
            }
        }
        return Ok(Some(true));
    }
    let mut origin = body.origin;
    if mover.extra.tucked && airborne {
        origin[2] -= TUCK_LIFT;
    }
    if hull_fits(origin, PLAYER_MINS, PLAYER_MAXS, trace)? {
        body.origin = origin;
        body.mins = PLAYER_MINS;
        body.maxs = PLAYER_MAXS;
        mover.extra.crouched = false;
        mover.extra.tucked = false;
        return Ok(Some(false));
    }
    Ok(None)
}
// ANCHOR_END: stance

// ANCHOR: dodge_detect
/// Look for a double tap in this command. A press is a direction
/// key that was up in the previous command and is down in this one;
/// two presses of the same key within [`DODGE_WINDOW_MS`] are a
/// dodge. The commands carry the keys as axis bytes, so this sees
/// exactly what the server sees, whatever the frame rate.
fn detect_dodge(extra: &mut Extra, cmd: &UserCmd) -> Option<Dir> {
    let down = [
        cmd.forward > 0,
        cmd.forward < 0,
        cmd.right < 0,
        cmd.right > 0,
    ];
    let mut dodge = None;
    for (i, dir) in Dir::ALL.into_iter().enumerate() {
        if down[i] && !extra.held[i] {
            if cmd.server_time - extra.last_press[i] <= DODGE_WINDOW_MS && dodge.is_none() {
                dodge = Some(dir);
                extra.last_press[i] = NEVER;
            } else {
                extra.last_press[i] = cmd.server_time;
            }
        }
        extra.held[i] = down[i];
    }
    dodge
}
// ANCHOR_END: dodge_detect

// ANCHOR: step
/// Run one command: cut its time span into steps, and for each one
/// update the view, find the ground, choose the stance, jump or
/// dodge, apply friction and acceleration, slide through the world,
/// and find the ground again. `trace` answers every sweep; an `Err`
/// from it stops the step and is returned, and the failing sweep's
/// primitive leaves the body as it was.
///
/// A press of the jump key or a double tap is a fact about the
/// command, not about each slice of it, so both are read once and
/// acted on in the command's first slice.
pub fn step<T, E>(mover: &mut Mover, cmd: &UserCmd, trace: &mut T) -> Result<Moves, E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    let limits = SliceLimits {
        max_slice_ms: SLICE_MS,
        max_catch_up_ms: Some(1000),
    };
    let slices = movement::slice_command_time(mover.command_time, cmd.server_time, limits);
    mover.command_time = slices.start_time();
    let mut moves = Moves::default();
    let mut fresh_jump = cmd.up > 0 && !mover.extra.jump_held;
    mover.extra.jump_held = cmd.up > 0;
    let mut dodge = detect_dodge(&mut mover.extra, cmd);
    for slice in slices {
        let dt = slice.msec as f32 / 1000.0;
        mover.view = movement::update_view_angles(cmd.angles, &mut mover.delta_angles, PITCH_LIMIT);
        mover.ground = movement::ground_trace(&mut mover.body, &GroundParams::STOCK, trace)?;
        if mover.ground.walking {
            mover.extra.air_jumps = 0;
        }
        if let Some(now) = set_stance(mover, cmd.up < 0, trace)? {
            moves.stance = Some(now);
        }

        // Jumping is the game's policy, not the SDK's: change the
        // velocity first, then let the primitives run on it.
        let fresh = core::mem::take(&mut fresh_jump);
        let tapped = dodge.take();
        if cmd.up > 0 && mover.ground.walking {
            mover.body.velocity[2] = JUMP_VELOCITY;
            mover.ground = GroundState::AIRBORNE;
            moves.jumped = true;
        } else if fresh && !mover.ground.walking && mover.extra.air_jumps < MAX_AIR_JUMPS {
            mover.body.velocity[2] = mover.body.velocity[2].max(AIR_JUMP_VELOCITY);
            mover.extra.air_jumps += 1;
            mover.ground = GroundState::AIRBORNE;
            moves.air_jumped = true;
        }

        let mut axes = MoveAxes::from_usercmd(cmd);
        axes.up = 0;
        let scale = movement::cmd_scale(axes, SPEED);
        let yaw = mover.view[1] * (core::f32::consts::TAU / 360.0);
        let (sy, cy) = (sinf(yaw), cosf(yaw));
        let forward = [cy, sy, 0.0];
        let right = [sy, -cy, 0.0];
        if let Some(dir) = tapped {
            let ready = cmd.server_time >= mover.extra.dodge_ready_at;
            if ready && mover.ground.walking && !mover.extra.crouched {
                let along = match dir {
                    Dir::Forward => forward,
                    Dir::Back => movement::math::scale(forward, -1.0),
                    Dir::Right => right,
                    Dir::Left => movement::math::scale(right, -1.0),
                };
                mover.body.velocity = [along[0] * DODGE_SPEED, along[1] * DODGE_SPEED, DODGE_LIFT];
                mover.extra.dodge_ready_at = cmd.server_time + DODGE_COOLDOWN_MS;
                mover.ground = GroundState::AIRBORNE;
                moves.dodged = Some(dir);
            }
        }
        let wish = movement::math::add(
            movement::math::scale(forward, axes.forward as f32 * scale),
            movement::math::scale(right, axes.right as f32 * scale),
        );
        let (wish_dir, mut wish_speed) = movement::math::normalize(wish);
        if mover.extra.crouched && mover.ground.walking {
            wish_speed = wish_speed.min(SPEED * CROUCH_SCALE);
        }

        let friction = Friction {
            ground: mover.ground.walking.then_some(GroundFriction {
                friction: FRICTION,
                stop_speed: STOP_SPEED,
            }),
            ..Friction::default()
        };
        let up = mover.body.up_normal;
        mover.body.velocity = movement::apply_friction(
            mover.body.velocity,
            dt,
            &friction,
            mover.ground.walking.then_some(up),
        );
        mover.body.velocity = movement::accelerate(
            mover.body.velocity,
            wish_dir,
            wish_speed,
            if mover.ground.walking {
                GROUND_ACCEL
            } else {
                AIR_ACCEL
            },
            dt,
            AccelMode::StrafeJump,
        );
        movement::step_slide_move(
            &mut mover.body,
            &mover.ground,
            [0.0, 0.0, -GRAVITY],
            dt,
            &StepParams::STOCK,
            trace,
        )?;
        mover.ground = movement::ground_trace(&mut mover.body, &GroundParams::STOCK, trace)?;
        mover.command_time = slice.end_time;
    }
    Ok(moves)
}
// ANCHOR_END: step

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::Plane;

    /// A world that is one infinite floor, top face at z = 0.
    fn floor(sweep: Sweep) -> Result<TraceResult, ()> {
        let bottom_start = sweep.start[2] + sweep.mins[2];
        let bottom_end = sweep.end[2] + sweep.mins[2];
        let up = Plane {
            normal: [0.0, 0.0, 1.0],
            dist: 0.0,
            kind: 2,
            signbits: 0,
        };
        let mut hit = TraceResult {
            all_solid: false,
            start_solid: false,
            fraction: 1.0,
            end_pos: sweep.end,
            plane: Plane::default(),
            surface_flags: 0,
            contents: 0,
            entity_num: contracts::EntityNum::NONE.get() as i32,
        };
        if bottom_end >= 0.0 {
            return Ok(hit);
        }
        hit.plane = up;
        hit.contents = 1;
        hit.entity_num = crate::ENTITYNUM_WORLD;
        if bottom_start < 0.0 {
            hit.start_solid = true;
            hit.all_solid = true;
            hit.fraction = 0.0;
            hit.end_pos = sweep.start;
        } else {
            hit.fraction = bottom_start / (bottom_start - bottom_end);
            for (i, end) in hit.end_pos.iter_mut().enumerate() {
                *end = sweep.start[i] + (sweep.end[i] - sweep.start[i]) * hit.fraction;
            }
        }
        Ok(hit)
    }

    fn cmd(time: i32) -> UserCmd {
        UserCmd {
            server_time: time,
            angles: [0; 3],
            buttons: 0,
            weapon: 0,
            forward: 0,
            right: 0,
            up: 0,
        }
    }

    /// A mover standing on the floor, clock at 1000, facing +x.
    fn standing() -> Mover {
        let mut mover = Mover::at([0.0, 0.0, 24.0]);
        mover.begin(&cmd(1000), 0.0);
        mover
    }

    #[test]
    fn standing_still_stays_put_on_the_floor() {
        let mut mover = standing();
        step(&mut mover, &cmd(1100), &mut floor).unwrap();
        assert!(mover.ground.walking);
        assert!(
            (mover.body.origin[2] - 24.0).abs() < 0.5,
            "{:?}",
            mover.body
        );
        assert_eq!(mover.command_time, 1100);
    }

    #[test]
    fn forward_accelerates_along_the_view_yaw() {
        let mut mover = standing();
        let mut forward = cmd(1500);
        forward.forward = 127;
        step(&mut mover, &forward, &mut floor).unwrap();
        assert!(mover.body.origin[0] > 40.0, "{:?}", mover.body.origin);
        assert!(mover.body.origin[1].abs() < 1.0, "{:?}", mover.body.origin);
        assert!(mover.body.velocity[0] <= SPEED + 1.0);
    }

    #[test]
    fn begin_faces_the_spawn_yaw_whatever_the_client_angles() {
        let mut mover = Mover::at([0.0, 0.0, 24.0]);
        let mut first = cmd(1000);
        first.angles = [0, 5000, 0];
        mover.begin(&first, 90.0);
        let mut forward = cmd(1300);
        forward.angles = first.angles;
        forward.forward = 127;
        step(&mut mover, &forward, &mut floor).unwrap();
        assert!((mover.view[1] - 90.0).abs() < 0.1, "{:?}", mover.view);
        assert!(mover.body.origin[1] > 20.0, "{:?}", mover.body.origin);
        assert!(mover.body.origin[0].abs() < 2.0, "{:?}", mover.body.origin);
    }

    #[test]
    fn jump_leaves_the_floor_and_lands_again() {
        let mut mover = standing();
        let mut jump = cmd(1100);
        jump.up = 127;
        step(&mut mover, &jump, &mut floor).unwrap();
        assert!(!mover.ground.walking);
        assert!(mover.body.origin[2] > 30.0, "{:?}", mover.body.origin);
        // Released: gravity brings the player back in about 0.7 s.
        let mut later = cmd(2000);
        later.up = 0;
        step(&mut mover, &later, &mut floor).unwrap();
        assert!(mover.ground.walking);
        assert!((mover.body.origin[2] - 24.0).abs() < 0.5);
    }

    #[test]
    fn jump_peaks_near_the_stock_height() {
        // v^2 / 2g = 270^2 / 1600, about 45.6 units.
        let mut mover = standing();
        let mut peak = 0.0f32;
        let mut jump = cmd(1016);
        jump.up = 127;
        step(&mut mover, &jump, &mut floor).unwrap();
        for i in 2..60 {
            let mut c = cmd(1000 + i * 16);
            c.up = 127;
            step(&mut mover, &c, &mut floor).unwrap();
            peak = peak.max(mover.body.origin[2] - 24.0);
        }
        assert!((peak - 45.6).abs() < 4.0, "peak {peak}");
    }

    /// A world with the floor at z = 0 and a ceiling at `ceil`.
    fn room(ceil: f32) -> impl FnMut(Sweep) -> Result<TraceResult, ()> {
        move |sweep: Sweep| {
            let (bottom_s, bottom_e) =
                (sweep.start[2] + sweep.mins[2], sweep.end[2] + sweep.mins[2]);
            let (top_s, top_e) = (sweep.start[2] + sweep.maxs[2], sweep.end[2] + sweep.maxs[2]);
            let mut hit = TraceResult {
                all_solid: false,
                start_solid: false,
                fraction: 1.0,
                end_pos: sweep.end,
                plane: Plane::default(),
                surface_flags: 0,
                contents: 0,
                entity_num: contracts::EntityNum::NONE.get() as i32,
            };
            if bottom_s < 0.0 || top_s > ceil {
                hit.start_solid = true;
                hit.all_solid = true;
                hit.fraction = 0.0;
                hit.end_pos = sweep.start;
                hit.contents = 1;
                return Ok(hit);
            }
            let fraction = if bottom_e < 0.0 {
                hit.plane = Plane {
                    normal: [0.0, 0.0, 1.0],
                    dist: 0.0,
                    kind: 2,
                    signbits: 0,
                };
                bottom_s / (bottom_s - bottom_e)
            } else if top_e > ceil {
                hit.plane = Plane {
                    normal: [0.0, 0.0, -1.0],
                    dist: -ceil,
                    kind: 2,
                    signbits: 0,
                };
                (ceil - top_s) / (top_e - top_s)
            } else {
                return Ok(hit);
            };
            hit.contents = 1;
            hit.entity_num = crate::ENTITYNUM_WORLD;
            hit.fraction = fraction;
            for (i, end) in hit.end_pos.iter_mut().enumerate() {
                *end = sweep.start[i] + (sweep.end[i] - sweep.start[i]) * fraction;
            }
            Ok(hit)
        }
    }

    /// Run commands every 16 ms from `from` up to `to`, each built by
    /// `make` from its time, and collect what each one did.
    fn run(
        mover: &mut Mover,
        world: &mut impl FnMut(Sweep) -> Result<TraceResult, ()>,
        from: i32,
        to: i32,
        mut make: impl FnMut(i32) -> UserCmd,
    ) -> tally::Log {
        let mut log = tally::Log::default();
        let mut t = from;
        while t <= to {
            let moves = step(mover, &make(t), world).unwrap();
            log.jumps += moves.jumped as u32;
            log.air_jumps += moves.air_jumped as u32;
            log.dodges += moves.dodged.is_some() as u32;
            if moves.dodged.is_some() {
                log.dodge_dir = moves.dodged;
            }
            log.peak = log.peak.max(mover.body.origin[2] - 24.0);
            t += 16;
        }
        log
    }

    mod tally {
        use super::Dir;
        #[derive(Default)]
        pub struct Log {
            pub jumps: u32,
            pub air_jumps: u32,
            pub dodges: u32,
            pub dodge_dir: Option<Dir>,
            /// Highest the origin got above its resting height.
            pub peak: f32,
        }
    }

    fn with(time: i32, forward: i8, right: i8, up: i8) -> UserCmd {
        UserCmd {
            forward,
            right,
            up,
            ..cmd(time)
        }
    }

    /// The jump key down for the first `tap` ms after 1016, up
    /// until `again`, then down for good.
    fn two_presses(tap: i32, again: i32) -> impl FnMut(i32) -> UserCmd {
        move |t| {
            let down = (t - 1000 <= tap) || (t - 1000 >= again);
            with(t, 0, 0, if down { 127 } else { 0 })
        }
    }

    #[test]
    fn a_second_press_in_the_air_jumps_again() {
        // First press at 1016, released after 48 ms, pressed again 240 ms
        // in, while still rising at 270 - 800 * 0.24 = 78 units/s.
        let mut mover = standing();
        let log = run(&mut mover, &mut floor, 1016, 1700, two_presses(48, 240));
        assert_eq!((log.jumps, log.air_jumps), (1, 1));
        // The second jump lifts the speed to 230 at about 42 units up,
        // and 230^2 / 1600 = 33 more units of height.
        assert!((log.peak - 75.6).abs() < 6.0, "peak {}", log.peak);
    }

    #[test]
    fn holding_the_key_is_not_a_second_press() {
        let mut mover = standing();
        let log = run(&mut mover, &mut floor, 1016, 1500, |t| with(t, 0, 0, 127));
        assert_eq!(log.air_jumps, 0);
        assert!((log.peak - 45.6).abs() < 4.0, "peak {}", log.peak);
    }

    #[test]
    fn only_one_jump_in_the_air_until_the_floor_is_touched() {
        let mut mover = standing();
        // Press, release, press, release, press: three presses, the
        // first from the floor, the second in the air, the third refused.
        let keys = |t: i32| {
            let k = t - 1000;
            let down = matches!(k, 16..=32 | 144..=160 | 272..=288);
            with(t, 0, 0, if down { 127 } else { 0 })
        };
        let log = run(&mut mover, &mut floor, 1016, 2400, keys);
        assert_eq!((log.jumps, log.air_jumps), (1, 1));
        // After landing the air jump is available again.
        assert!(mover.ground.walking);
        assert_eq!(mover.extra.air_jumps, 0);
    }

    #[test]
    fn the_air_jump_never_slows_a_rising_player() {
        // Pressed 32 ms after takeoff, at about 245 units/s up: the
        // speed stays, it is not cut back to 230.
        let mut mover = standing();
        run(&mut mover, &mut floor, 1016, 1016, |t| with(t, 0, 0, 127));
        run(&mut mover, &mut floor, 1032, 1032, |t| with(t, 0, 0, 0));
        let before = mover.body.velocity[2];
        let log = run(&mut mover, &mut floor, 1048, 1048, |t| with(t, 0, 0, 127));
        assert_eq!(log.air_jumps, 1);
        assert!(before > AIR_JUMP_VELOCITY, "{before}");
        assert!(mover.body.velocity[2] > AIR_JUMP_VELOCITY - 20.0);
    }

    /// A tap of `right`: down at `at`, up one command later.
    fn taps(times: &'static [i32], key: fn(i8) -> (i8, i8)) -> impl FnMut(i32) -> UserCmd {
        move |t| {
            let down = times.contains(&t);
            let (f, r) = key(if down { 127 } else { 0 });
            with(t, f, r, 0)
        }
    }

    #[test]
    fn a_double_tap_dodges_sideways() {
        let mut mover = standing();
        run(&mut mover, &mut floor, 1016, 1100, |t| with(t, 0, 0, 0));
        // Down at 1196, up at 1212, down again at 1228 (32 ms apart).
        let log = run(
            &mut mover,
            &mut floor,
            1116,
            1250,
            taps(&[1196, 1228], |v| (0, v)),
        );
        assert_eq!(log.dodges, 1);
        assert_eq!(log.dodge_dir, Some(Dir::Right));
        // Facing +x, right is -y: the dodge goes there at 400 and lifts.
        assert!(mover.body.velocity[1] < -300.0, "{:?}", mover.body.velocity);
        assert!(mover.body.origin[1] < -5.0);
        assert!(!mover.ground.walking);
        assert!(mover.body.origin[2] > 24.5, "{:?}", mover.body.origin);
    }

    #[test]
    fn each_direction_dodges_its_own_way() {
        type Keys = fn(i8) -> (i8, i8);
        let cases: [(Keys, Dir, usize, f32); 4] = [
            (|v| (v, 0), Dir::Forward, 0, 1.0),
            (|v| (-v, 0), Dir::Back, 0, -1.0),
            (|v| (0, -v), Dir::Left, 1, 1.0),
            (|v| (0, v), Dir::Right, 1, -1.0),
        ];
        for (key, dir, axis, sign) in cases {
            let mut mover = standing();
            run(&mut mover, &mut floor, 1016, 1100, |t| with(t, 0, 0, 0));
            let log = run(&mut mover, &mut floor, 1116, 1250, taps(&[1196, 1228], key));
            assert_eq!(log.dodge_dir, Some(dir));
            assert!(
                mover.body.velocity[axis] * sign > 300.0,
                "{dir:?} {:?}",
                mover.body.velocity
            );
        }
    }

    #[test]
    fn a_single_tap_or_a_held_key_does_not_dodge() {
        let mut mover = standing();
        let log = run(
            &mut mover,
            &mut floor,
            1016,
            1600,
            taps(&[1196], |v| (0, v)),
        );
        assert_eq!(log.dodges, 0);
        let mut mover = standing();
        let log = run(&mut mover, &mut floor, 1016, 1600, |t| {
            with(t, 0, if t >= 1200 { 127 } else { 0 }, 0)
        });
        assert_eq!(log.dodges, 0);
    }

    #[test]
    fn taps_too_far_apart_do_not_dodge() {
        let mut mover = standing();
        // 1208 and 1528: 320 ms, just past the 300 ms window.
        let log = run(
            &mut mover,
            &mut floor,
            1016,
            1700,
            taps(&[1208, 1528], |v| (0, v)),
        );
        assert_eq!(log.dodges, 0);
        // 1208 and 1496: 288 ms, inside it.
        let mut mover = standing();
        let log = run(
            &mut mover,
            &mut floor,
            1016,
            1700,
            taps(&[1208, 1496], |v| (0, v)),
        );
        assert_eq!(log.dodges, 1);
    }

    #[test]
    fn a_dodge_needs_the_floor_and_waits_out_its_cooldown() {
        // In the air: two taps while jumping do nothing.
        let mut mover = standing();
        run(&mut mover, &mut floor, 1016, 1016, |t| with(t, 0, 0, 127));
        let log = run(
            &mut mover,
            &mut floor,
            1032,
            1200,
            taps(&[1100, 1132], |v| (0, v)),
        );
        assert_eq!(log.dodges, 0);
        // The dodge at 1240 lands about 500 ms later. A double tap on
        // the floor at 1816..1848 is inside the 800 ms cooldown
        // (ready at 2040) and is refused; the one at 2104..2136 goes.
        let mut mover = standing();
        let keys = |t: i32| {
            let down = matches!(t, 1208 | 1240 | 1816 | 1848 | 2104 | 2136);
            with(t, 0, if down { 127 } else { 0 }, 0)
        };
        let log = run(&mut mover, &mut floor, 1016, 1500, keys);
        assert_eq!(log.dodges, 1);
        let log = run(&mut mover, &mut floor, 1512, 1900, keys);
        assert_eq!(log.dodges, 0, "still cooling down");
        let log = run(&mut mover, &mut floor, 1912, 2300, keys);
        assert_eq!(log.dodges, 1, "ready again");
    }

    #[test]
    fn crouching_shrinks_the_hull_and_the_eye() {
        let mut mover = standing();
        assert_eq!(mover.view_height(), crate::VIEW_HEIGHT);
        run(&mut mover, &mut floor, 1016, 1100, |t| with(t, 0, 0, -127));
        assert!(mover.extra.crouched);
        assert_eq!(mover.body.maxs[2], CROUCH_MAXS_Z);
        assert_eq!(mover.body.mins, PLAYER_MINS);
        assert_eq!(mover.view_height(), CROUCH_VIEW_HEIGHT);
        // Released with room above: the hull grows back.
        run(&mut mover, &mut floor, 1116, 1200, |t| with(t, 0, 0, 0));
        assert!(!mover.extra.crouched);
        assert_eq!(mover.body.maxs, PLAYER_MAXS);
    }

    #[test]
    fn a_crouched_player_walks_at_a_quarter_speed() {
        let mut mover = standing();
        run(&mut mover, &mut floor, 1016, 1800, |t| UserCmd {
            forward: 127,
            up: -127,
            ..cmd(t)
        });
        let speed = crate::horizontal_speed(mover.body.velocity);
        assert!((speed - SPEED * CROUCH_SCALE).abs() < 2.0, "{speed}");
    }

    #[test]
    fn standing_up_waits_for_room() {
        // A ceiling at 40: the crouched hull (top 40 at rest) fits, the
        // standing one (top 56) does not.
        let mut world = room(40.0);
        let mut mover = standing();
        run(&mut mover, &mut world, 1016, 1100, |t| with(t, 0, 0, -127));
        assert!(mover.extra.crouched);
        run(&mut mover, &mut world, 1116, 1400, |t| with(t, 0, 0, 0));
        assert!(mover.extra.crouched, "no room to stand");
        assert_eq!(mover.body.maxs[2], CROUCH_MAXS_Z);
        // Walking out from under keeps working at the crouch speed.
        run(&mut mover, &mut world, 1416, 1900, |t| UserCmd {
            forward: 127,
            ..cmd(t)
        });
        assert!(mover.body.origin[0] > 20.0, "{:?}", mover.body.origin);
    }

    #[test]
    fn crouching_in_the_air_pulls_the_feet_up() {
        // The same jump with and without a crouch at the top: the head
        // ends up where it was, the soles 16 units higher.
        let jump = |crouch: bool| {
            let mut mover = standing();
            run(&mut mover, &mut floor, 1016, 1016, |t| with(t, 0, 0, 127));
            let mut feet = f32::MIN;
            let mut head = f32::MIN;
            let mut t = 1032;
            while t < 1200 {
                let up = if crouch && t >= 1200 - 16 * 6 {
                    -127
                } else {
                    0
                };
                step(&mut mover, &with(t, 0, 0, up), &mut floor).unwrap();
                feet = feet.max(mover.body.origin[2] + mover.body.mins[2]);
                head = head.max(mover.body.origin[2] + mover.body.maxs[2]);
                t += 16;
            }
            (feet, head, mover)
        };
        let (plain_feet, plain_head, _) = jump(false);
        let (tucked_feet, tucked_head, mover) = jump(true);
        assert!(mover.extra.tucked && mover.extra.crouched);
        assert!(
            (tucked_feet - plain_feet - TUCK_LIFT).abs() < 3.0,
            "{plain_feet} {tucked_feet}"
        );
        assert!(
            (tucked_head - plain_head).abs() < 3.0,
            "{plain_head} {tucked_head}"
        );
    }

    #[test]
    fn crouching_and_standing_in_the_air_gains_nothing() {
        let mut mover = standing();
        run(&mut mover, &mut floor, 1016, 1016, |t| with(t, 0, 0, 127));
        run(&mut mover, &mut floor, 1032, 1048, |t| with(t, 0, 0, 0));
        // Freeze the comparison at one instant: a stance flip in a
        // zero-length command moves no time, so any origin change is
        // the stance's.
        let z = mover.body.origin[2];
        let mut flip = mover;
        flip.command_time = 1048;
        step(&mut flip, &with(1048, 0, 0, -127), &mut floor).unwrap();
        assert_eq!(
            flip.body.origin[2], z,
            "a zero-length command moves nothing"
        );
        let mut t = 1064;
        let mut tucked = mover;
        step(&mut tucked, &with(t, 0, 0, -127), &mut floor).unwrap();
        let lifted = tucked.body.origin[2];
        let mut straight = mover;
        step(&mut straight, &with(t, 0, 0, 0), &mut floor).unwrap();
        assert!((lifted - straight.body.origin[2] - TUCK_LIFT).abs() < 0.5);
        t += 16;
        step(&mut tucked, &with(t, 0, 0, 0), &mut floor).unwrap();
        step(&mut straight, &with(t, 0, 0, 0), &mut floor).unwrap();
        assert!(!tucked.extra.crouched && !tucked.extra.tucked);
        assert!(
            (tucked.body.origin[2] - straight.body.origin[2]).abs() < 1.0,
            "{} {}",
            tucked.body.origin[2],
            straight.body.origin[2]
        );
    }

    #[test]
    fn launch_puts_the_player_in_the_air_with_the_velocity() {
        let mut mover = standing();
        step(&mut mover, &cmd(1016), &mut floor).unwrap();
        assert!(mover.ground.walking);
        mover.launch([100.0, 0.0, 500.0]);
        assert!(!mover.ground.walking);
        step(&mut mover, &cmd(1100), &mut floor).unwrap();
        assert!(
            mover.body.origin[2] > 40.0 && mover.body.origin[0] > 5.0,
            "{:?}",
            mover.body.origin
        );
    }

    #[test]
    fn relocate_moves_and_turns_the_player_whatever_the_command_angles() {
        let mut mover = standing();
        let mut c = cmd(1016);
        c.angles = [300, 7000, 0];
        step(&mut mover, &c, &mut floor).unwrap();
        mover.relocate(&c, [500.0, -200.0, 24.0], 90.0);
        assert_eq!(mover.body.origin, [500.0, -200.0, 24.0]);
        assert!((mover.body.velocity[1] - TELEPORT_SPEED).abs() < 1.0);
        assert!(mover.body.velocity[0].abs() < 1.0);
        // The next command, with the same raw angles, faces +y, level.
        c.server_time = 1032;
        step(&mut mover, &c, &mut floor).unwrap();
        assert!((mover.view[1] - 90.0).abs() < 0.1, "{:?}", mover.view);
        assert!(mover.view[0].abs() < 0.1);
    }

    #[test]
    fn a_failing_trace_is_returned_not_swallowed() {
        let mut mover = standing();
        let mut forward = cmd(1100);
        forward.forward = 127;
        let result = step(&mut mover, &forward, &mut |_| Err("fault"));
        assert_eq!(result, Err("fault"));
    }

    #[test]
    fn a_long_gap_is_bounded_by_the_catch_up_limit() {
        let mut mover = standing();
        let mut forward = cmd(1000 + 60_000);
        forward.forward = 127;
        step(&mut mover, &forward, &mut floor).unwrap();
        // One second of acceleration, not a minute: well under
        // speed * 60 units, and the clock still ends at the command.
        assert!(mover.body.origin[0] < 400.0, "{:?}", mover.body.origin);
        assert_eq!(mover.command_time, 61_000);
    }
}
