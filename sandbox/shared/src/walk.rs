//! Walking: the one movement routine the game runs. It sits in the
//! shared side because whoever moves a player must move it the same
//! way. Today only the server calls it; the prediction chapter adds
//! the client as a second caller of the same function over its own
//! copy of the state.
//!
//! The routine owns no collision and reads no wire words. The
//! caller hands it a [`UserCmd`] and a trace closure, and gets the
//! moved [`Mover`] back.

use contracts::{TraceResult, UserCmd, Vec3};
use movement::{
    AccelMode, Friction, GroundFriction, GroundParams, GroundState, KinematicBody, MoveAxes,
    SliceLimits, StepParams,
};
pub use movement::Sweep;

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
        }
    }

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

// ANCHOR: step
/// Run one command: cut its time span into steps, and for each one
/// update the view, find the ground, jump, apply friction and
/// acceleration, slide through the world, and find the ground
/// again. `trace` answers every sweep; an `Err` from it stops the
/// step and is returned, and the failing sweep's primitive leaves
/// the body as it was.
pub fn step<T, E>(mover: &mut Mover, cmd: &UserCmd, trace: &mut T) -> Result<(), E>
where
    T: FnMut(Sweep) -> Result<TraceResult, E>,
{
    let limits = SliceLimits {
        max_slice_ms: SLICE_MS,
        max_catch_up_ms: Some(1000),
    };
    let slices = movement::slice_command_time(mover.command_time, cmd.server_time, limits);
    mover.command_time = slices.start_time();
    for slice in slices {
        let dt = slice.msec as f32 / 1000.0;
        mover.view = movement::update_view_angles(cmd.angles, &mut mover.delta_angles, PITCH_LIMIT);
        mover.ground = movement::ground_trace(&mut mover.body, &GroundParams::STOCK, trace)?;

        // Jumping is the game's policy, not the SDK's: change the
        // velocity first, then let the primitives run on it.
        if cmd.up > 0 && mover.ground.walking {
            mover.body.velocity[2] = JUMP_VELOCITY;
            mover.ground = GroundState::AIRBORNE;
        }

        let mut axes = MoveAxes::from_usercmd(cmd);
        axes.up = 0;
        let scale = movement::cmd_scale(axes, SPEED);
        let yaw = mover.view[1] * (core::f32::consts::TAU / 360.0);
        let (sy, cy) = (sinf(yaw), cosf(yaw));
        let forward = [cy, sy, 0.0];
        let right = [sy, -cy, 0.0];
        let wish = movement::math::add(
            movement::math::scale(forward, axes.forward as f32 * scale),
            movement::math::scale(right, axes.right as f32 * scale),
        );
        let (wish_dir, wish_speed) = movement::math::normalize(wish);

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
    Ok(())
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
        assert!((mover.body.origin[2] - 24.0).abs() < 0.5, "{:?}", mover.body);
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
