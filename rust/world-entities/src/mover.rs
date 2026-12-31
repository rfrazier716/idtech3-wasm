//! Kinematic brush movers: plain state the game stores per brush entity.
//!
//! C is the spec: `engine/code/game/g_mover.c` (`InitMover`,
//! `SetMoverState`, `MatchTeam`, `Use_BinaryMover`, `ReturnToPos1`,
//! `Reached_BinaryMover`, `Reached_Train`, `Think_BeginMoving`,
//! `SP_func_rotating`, `SP_func_bobbing`, `SP_func_pendulum`), run as
//! QVM code, so every float expression is f32 and `sqrt` is the
//! correctly rounded one ([`deterministic_math::sqrt`]).
//!
//! # Time
//!
//! Integer server milliseconds (`i32`), the `sync` trajectory time
//! base. Durations and waits are `i32` milliseconds. Comparisons of a
//! time against a deadline use the stock plain `>=` on `i32`, so a
//! deadline that overflows `i32` behaves as stock does (never reached);
//! no mover here wraps time on its own.
//!
//! # Output
//!
//! A mover never writes the game's entity. Every state change returns a
//! [`MoverUpdate`]: which trajectory channel to replace (origin or
//! angles) and the new `sync::Trajectory`. The game copies it into its
//! replicated entity state and its wire words; the client evaluates the
//! same `sync` trajectory. Arrivals come back as [`Arrival`]s; firing
//! targets, sounds, area portals and loop sounds are the game's.
//!
//! Using `sync`'s trajectory type directly (rather than a private copy)
//! is deliberate: the server evaluates a mover with the same code the
//! client predicts it with, and a game that keeps movers keeps `sync`
//! anyway to replicate them. The parser, rider math and apex solver do
//! not touch `sync`; a game that wants only those still links it, a
//! small pure crate, which is the accepted cost of one trajectory type.
//!
//! # Teams
//!
//! Stock teams move as one: `MatchTeam` sets every member to the same
//! state at the same time, each with its own duration. The leader's
//! [`BinaryMover::activate`] decides; the game applies the returned
//! state and time to each member with [`BinaryMover::set_state`].
//! Moving the team through the world is [`crate::try_push_mover_team`].

use crate::Vec3;
use sync::Trajectory;

/// Which of an entity's two trajectories an update replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoverChannel {
    /// The position trajectory (stock `s.pos`).
    Origin,
    /// The angles trajectory (stock `s.apos`), in degrees.
    Angles,
}

/// A trajectory the game must store on `channel`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoverUpdate {
    pub channel: MoverChannel,
    pub trajectory: Trajectory,
}

/// A mover reached a stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// A binary mover reached position 1 (closed, at rest).
    Pos1,
    /// A binary mover reached position 2 (open, activated).
    Pos2,
    /// A train reached the end of its leg; the game starts the next one
    /// with [`TrainMover::start_leg`] and fires the corner's targets.
    LegEnd,
}

/// Where a binary mover is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryMoverState {
    Pos1,
    Pos2,
    Moving1To2,
    Moving2To1,
}

/// What activating a binary mover did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activation {
    /// The mover started moving (from rest, or reversing part way).
    /// Team members get `set_state(state, at_ms)`; `update` is this
    /// mover's own new trajectory, already applied to it.
    Move {
        state: BinaryMoverState,
        at_ms: i32,
        update: MoverUpdate,
    },
    /// The mover was at position 2: its return was pushed back to
    /// `return_at_ms` (or cancelled, `None`, by the stock think-time
    /// rule); no trajectory changed.
    HoldOpen { return_at_ms: Option<i32> },
}

/// What one [`BinaryMover::step`] did. An arrival and a new trajectory
/// can both happen in one step (a zero wait returns at once); `update`
/// is the last trajectory set.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MoverStep {
    pub arrival: Option<Arrival>,
    pub update: Option<MoverUpdate>,
}

/// A two-position mover: doors, plats, buttons, and on the angles
/// channel rotating doors (`pos1`/`pos2` are angles in degrees and
/// speed is degrees per second; six of seven post-Q3A games added this
/// beside the linear door, with the same state machine).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BinaryMover {
    pub channel: MoverChannel,
    pub pos1: Vec3,
    pub pos2: Vec3,
    /// Travel time between the positions, `>= 1`.
    pub duration_ms: i32,
    /// Wait at position 2 before returning (stock `wait`, already in
    /// milliseconds).
    pub wait_ms: i32,
    /// Delay between activation from rest and the start of motion.
    /// Stock is 50 ms ("level.time hasn't been advanced yet" when a
    /// player triggers it); [`BinaryMover::new`] sets that.
    pub start_delay_ms: i32,
    pub state: BinaryMoverState,
    /// When the current state began (stock `trTime`).
    pub state_time_ms: i32,
    /// When a mover at position 2 starts back (stock `nextthink` for
    /// `ReturnToPos1`); `None` is no return pending.
    pub return_at_ms: Option<i32>,
}

impl BinaryMover {
    /// The stock travel time: `distance * 1000 / speed` in f32,
    /// truncated to `i32`, at least 1; a `speed` of exactly 0 counts as
    /// 100 (`InitMover`). Negative or non-finite inputs follow the same
    /// expression and clamp (the `as i32` saturates, NaN gives 0 then 1).
    pub fn duration_for(pos1: Vec3, pos2: Vec3, speed: f32) -> i32 {
        let _ = (pos1, pos2, speed);
        todo!("fill: InitMover duration with the leaf length; speed 0 -> 100; <= 0 -> 1")
    }

    /// The stock door travel end: `pos1 + movedir * (dot(|movedir|,
    /// maxs - mins) - lip)` (`SP_func_door`). Plats, buttons and other
    /// games compute pos2 their own way and pass it to [`Self::new`].
    pub fn door_pos2(pos1: Vec3, movedir: Vec3, mins: Vec3, maxs: Vec3, lip: f32) -> Vec3 {
        let _ = (pos1, movedir, mins, maxs, lip);
        todo!("fill: SP_func_door distance expression, f32, stock order")
    }

    /// A mover at rest at `pos1`, travel time from [`Self::duration_for`],
    /// start delay 50 ms.
    pub fn new(channel: MoverChannel, pos1: Vec3, pos2: Vec3, speed: f32, wait_ms: i32) -> Self {
        BinaryMover {
            channel,
            pos1,
            pos2,
            duration_ms: Self::duration_for(pos1, pos2, speed),
            wait_ms,
            start_delay_ms: 50,
            state: BinaryMoverState::Pos1,
            state_time_ms: 0,
            return_at_ms: None,
        }
    }

    /// The trajectory for the current state (stock `SetMoverState`
    /// output): stationary at a position, or `LinearStop` from one
    /// position to the other with `delta = (to - from) * (1000.0 /
    /// duration)` in f32.
    pub fn trajectory(&self) -> Trajectory {
        todo!("fill: SetMoverState trajectory, f32 expression order as stock")
    }

    /// Enters `next` at `time_ms` (stock `SetMoverState`) and returns
    /// the new trajectory.
    pub fn set_state(&mut self, next: BinaryMoverState, time_ms: i32) -> MoverUpdate {
        let _ = (next, time_ms);
        todo!("fill: state, state_time, trajectory()")
    }

    /// Stock `Use_BinaryMover` for a team leader or a lone mover: from
    /// rest, start toward position 2 after `start_delay_ms`; at
    /// position 2, push the return back by `wait_ms`; while moving,
    /// reverse from the current point (`at = now - (duration -
    /// min(now - state_time, duration))`).
    pub fn activate(&mut self, now_ms: i32) -> Activation {
        let _ = now_ms;
        todo!("fill: Use_BinaryMover state machine")
    }

    /// True when a moving mover's trajectory has run its full duration
    /// at `now_ms` (stock `level.time >= trTime + trDuration` on a
    /// `LinearStop`).
    pub fn has_arrived(&self, now_ms: i32) -> bool {
        let _ = now_ms;
        todo!("fill: moving state and now >= state_time + duration")
    }

    /// One server tick, after the game pushed this mover's team.
    /// `team_moved` is whether that push succeeded: only then does a
    /// mover that has run its duration arrive (stock `G_MoverTeam`
    /// calls `reached` only after a successful move). Arriving at
    /// position 2 schedules the return at `now + wait_ms`; arriving at
    /// position 1 schedules nothing. Then, whether or not the push
    /// succeeded, a due return starts toward position 1 at `now_ms`
    /// (stock `G_RunThink`: a think time `<= 0` never runs, so a
    /// return scheduled at or before time 0 is dropped).
    pub fn step(&mut self, now_ms: i32, team_moved: bool) -> MoverStep {
        let _ = (now_ms, team_moved);
        todo!("fill: Reached_BinaryMover then ReturnToPos1 via the think rule")
    }
}

/// One leg of a train's path: from one corner to the next. The game
/// walks its own corner graph (a [`crate::TargetIndex`] over
/// `target`/`targetname`) and hands legs over one at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrainLeg {
    /// The corner the leg starts at (stock `next->s.origin`).
    pub from: Vec3,
    /// The corner the leg ends at (stock `next->nextTrain->s.origin`).
    pub to: Vec3,
    /// The starting corner's speed; `0.0` uses the train's own.
    pub speed: f32,
    /// The starting corner's wait before moving (stock `wait * 1000`);
    /// 0 moves at once.
    pub wait_ms: i32,
}

/// A path-corner train: a binary mover always moving from position 1
/// to position 2 of its current leg.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrainMover {
    /// The train's own speed (stock default 100, applied by the game).
    pub speed: f32,
    /// The current leg as a binary mover on the origin channel.
    pub leg: BinaryMover,
    /// When a corner wait ends and motion begins (stock
    /// `Think_BeginMoving`); `None` when not waiting.
    pub begin_at_ms: Option<i32>,
}

impl TrainMover {
    /// A train at rest at `origin` with its own `speed`.
    pub fn new(origin: Vec3, speed: f32) -> Self {
        let _ = (origin, speed);
        todo!("fill: leg at rest at origin")
    }

    /// Stock `Reached_Train` for the next leg: leg speed (corner's, else
    /// the train's, at least 1), duration `length * 1000 / speed`
    /// truncated, and a duration under 1 becomes 1 and reports
    /// `instant = true` (stock hides such a train from clients; that is
    /// the game's call). Starts moving at `now_ms`, or, with a corner
    /// wait, holds stationary at `from` until `now + wait`.
    pub fn start_leg(&mut self, leg: TrainLeg, now_ms: i32) -> (MoverUpdate, bool) {
        let _ = (leg, now_ms);
        todo!("fill: Reached_Train trajectory and the Think_BeginMoving wait")
    }

    /// One server tick after the team push: a due corner wait begins
    /// the move (`LinearStop` from `now_ms`); a successful push past
    /// the leg's duration reports [`Arrival::LegEnd`].
    pub fn step(&mut self, now_ms: i32, team_moved: bool) -> MoverStep {
        let _ = (now_ms, team_moved);
        todo!("fill: Think_BeginMoving, then arrival on a successful push")
    }
}

/// The axis a continuously rotating mover turns about. Stock
/// `func_rotating` picks yaw by default, spawnflag 4 roll (the angles
/// lane 2) and spawnflag 8 pitch (lane 0); mapping flags is the game's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RotateAxis {
    Pitch,
    Yaw,
    Roll,
}

/// A continuously rotating mover (stock `func_rotating`): a `Linear`
/// angles trajectory at `speed` degrees per second about one axis.
///
/// Stock keeps this trajectory for the whole map, so its angles grow
/// without bound and lose f32 precision over hours, as stock does. No
/// rebasing is done here: rebasing changes the angle the push code
/// differences against, so it would have to be the game's, in step with
/// its current angles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotator {
    pub base_angles: Vec3,
    pub axis: RotateAxis,
    pub speed: f32,
}

impl Rotator {
    /// The angles trajectory starting at `start_ms`.
    pub fn update(&self, start_ms: i32) -> MoverUpdate {
        let _ = start_ms;
        todo!("fill: Linear on Angles, delta on the axis lane")
    }
}

/// A sinusoidal bobber (stock `func_bobbing`): a `Sine` origin
/// trajectory of amplitude `height` along one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bobber {
    pub origin: Vec3,
    /// Lane 0, 1 or 2 (stock: spawnflag 1 x, 2 y, otherwise z).
    pub axis: usize,
    pub height: f32,
    /// Seconds per cycle (stock `speed`, default 4).
    pub period_s: f32,
    /// Cycle offset, 0.0 to 1.0 (stock `phase`).
    pub phase: f32,
}

impl Bobber {
    /// The origin trajectory: `duration = (period_s * 1000) as i32`,
    /// `time = (duration as f32 * phase) as i32`, f32 as stock. A
    /// duration of 0 or less is stationary in `sync` (stock divides by
    /// zero there).
    pub fn update(&self) -> MoverUpdate {
        todo!("fill: SP_func_bobbing trajectory")
    }
}

/// A pendulum (stock `func_pendulum`): a `Sine` angles trajectory on
/// roll of amplitude `swing_deg`, with the physical period of a beam of
/// the brush's length under the game's gravity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pendulum {
    pub base_angles: Vec3,
    /// Degrees each way (stock `speed`, default 30).
    pub swing_deg: f32,
    /// Cycle offset, 0.0 to 1.0 (stock `phase`).
    pub phase: f32,
    /// Period in milliseconds, from [`Pendulum::period_ms`].
    pub period_ms: i32,
}

impl Pendulum {
    /// The stock period: `length = max(|mins.z|, 8)`,
    /// `freq = 1 / (PI * 2) * sqrt(gravity / (3 * length))`,
    /// `(1000 / freq) as i32`, all f32. Gravity is the game's (stock
    /// `g_gravity`). Zero or negative gravity gives a non-finite
    /// frequency; the `as i32` saturates and the result is returned as
    /// is, and `sync` treats a period `<= 0` as stationary.
    pub fn period_ms(mins_z: f32, gravity: f32) -> i32 {
        let _ = (mins_z, gravity);
        todo!("fill: SP_func_pendulum frequency, f32, leaf sqrt")
    }

    /// The angles trajectory: `Sine`, `time = (period as f32 * phase) as
    /// i32`, `delta = [0, 0, swing_deg]`.
    pub fn update(&self) -> MoverUpdate {
        todo!("fill: SP_func_pendulum trajectory")
    }
}
