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
//! base. Durations and waits are `i32` milliseconds. Deadline
//! arithmetic wraps as the stock QVM `int` adds do, so a deadline
//! computed past `i32::MAX` wraps negative and is already reached,
//! exactly as stock's `level.time >= trTime + trDuration` sees it.
//! (Stock `wait` is a float of milliseconds, so its
//! `level.time + wait` loses precision past 2^24 ms, about 4.7 hours;
//! the integer `wait_ms` here is exact, an adaptation in the game's
//! favor.)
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
//! Stock teams move as one, but only the leader thinks:
//! `G_RunMover` returns at once for a team member, so a member's own
//! return timer (`Reached_BinaryMover` sets one on every part) never
//! runs. The orchestration a game must reproduce is:
//!
//! - [`BinaryMover::activate`] on the leader only; apply its
//!   `Activation::Move` state and time to every member with
//!   [`BinaryMover::set_state`] (stock `MatchTeam`). Each part keeps
//!   its own duration, so parts arrive at different times.
//! - Each tick, push the team with [`crate::try_push_mover_team`] --
//!   except while the leader is stationary on both channels, when
//!   stock `G_RunMover` skips the team move entirely. That quirk is
//!   the game's to reproduce: a slower member still travelling after
//!   the leader has arrived is not pushed and does not formally
//!   arrive (its trajectory still evaluates to its end for clients)
//!   until the leader moves again and the team push resumes.
//! - After a successful push, [`BinaryMover::step_member`] on every
//!   member (its own arrival, no return timer) and
//!   [`BinaryMover::step`] on the leader (its arrival plus the
//!   leader-only return timer). When the leader's return fires, its
//!   `MoverStep::team_state` carries the `(state, time)` to apply to
//!   every member with `set_state`, stock `ReturnToPos1`'s
//!   `MatchTeam`. A member's own `wait_ms` is therefore inert in a
//!   team, as stock's is; the leader's wait governs.

use crate::Vec3;
use sync::{Trajectory, TrajectoryKind};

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

/// What one [`BinaryMover::step`] or [`BinaryMover::step_member`]
/// did. An arrival and a new trajectory can both happen in one step
/// (a zero wait returns at once); `update` is the last trajectory set.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MoverStep {
    pub arrival: Option<Arrival>,
    pub update: Option<MoverUpdate>,
    /// Leader only: the return timer fired, so every team member
    /// gets `set_state(state, at_ms)` (stock `ReturnToPos1`'s
    /// `MatchTeam`). `None` for a member step, and for a leader step
    /// whose return did not fire.
    pub team_state: Option<(BinaryMoverState, i32)>,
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
    /// milliseconds; exact here, where stock's float wait loses
    /// precision past 2^24 ms). In a team only the leader's wait
    /// governs; a member's is inert, as stock's is.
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
        // InitMover: distance = VectorLength(pos2 - pos1); if (!speed)
        // speed = 100; trDuration = distance * 1000 / speed; <= 0 -> 1.
        let distance = deterministic_math::length(deterministic_math::sub(pos2, pos1));
        let speed = if speed == 0.0 { 100.0 } else { speed };
        let duration = (distance * 1000.0 / speed) as i32;
        if duration <= 0 { 1 } else { duration }
    }

    /// The stock door travel end: `pos1 + movedir * (dot(|movedir|,
    /// maxs - mins) - lip)` (`SP_func_door`). Plats, buttons and other
    /// games compute pos2 their own way and pass it to [`Self::new`].
    pub fn door_pos2(pos1: Vec3, movedir: Vec3, mins: Vec3, maxs: Vec3, lip: f32) -> Vec3 {
        // SP_func_door: abs_movedir = fabs(movedir) per lane;
        // size = maxs - mins; distance = DotProduct(abs_movedir, size)
        // - lip; pos2 = VectorMA(pos1, distance, movedir).
        let abs_movedir = [movedir[0].abs(), movedir[1].abs(), movedir[2].abs()];
        let size = deterministic_math::sub(maxs, mins);
        let distance = deterministic_math::dot(abs_movedir, size) - lip;
        deterministic_math::ma(pos1, distance, movedir)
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
        // SetMoverState. Stock leaves trDelta stale on the stationary
        // states; a sync Stationary ignores delta, so it is zero here
        // rather than carried. trDuration is the mover's duration in
        // every state, as stock keeps it.
        let (kind, base, delta) = match self.state {
            BinaryMoverState::Pos1 => (TrajectoryKind::Stationary, self.pos1, [0.0; 3]),
            BinaryMoverState::Pos2 => (TrajectoryKind::Stationary, self.pos2, [0.0; 3]),
            BinaryMoverState::Moving1To2 => (
                TrajectoryKind::LinearStop,
                self.pos1,
                deterministic_math::scale(
                    deterministic_math::sub(self.pos2, self.pos1),
                    1000.0 / self.duration_ms as f32,
                ),
            ),
            BinaryMoverState::Moving2To1 => (
                TrajectoryKind::LinearStop,
                self.pos2,
                deterministic_math::scale(
                    deterministic_math::sub(self.pos1, self.pos2),
                    1000.0 / self.duration_ms as f32,
                ),
            ),
        };
        Trajectory {
            kind,
            time_ms: self.state_time_ms,
            duration_ms: self.duration_ms,
            base,
            delta,
        }
    }

    /// Enters `next` at `time_ms` (stock `SetMoverState`) and returns
    /// the new trajectory.
    pub fn set_state(&mut self, next: BinaryMoverState, time_ms: i32) -> MoverUpdate {
        self.state = next;
        self.state_time_ms = time_ms;
        if next != BinaryMoverState::Pos2 {
            // Leaving (or never reaching) position 2 cancels a pending
            // return; entering Pos2 leaves scheduling to the arrival
            // in step(), as Reached_BinaryMover sets nextthink there.
            self.return_at_ms = None;
        }
        MoverUpdate {
            channel: self.channel,
            trajectory: self.trajectory(),
        }
    }

    /// Stock `Use_BinaryMover` for a team leader or a lone mover: from
    /// rest, start toward position 2 after `start_delay_ms`; at
    /// position 2, push the return back by `wait_ms`; while moving,
    /// reverse from the current point (`at = now - (duration -
    /// min(now - state_time, duration))`).
    pub fn activate(&mut self, now_ms: i32) -> Activation {
        // Use_BinaryMover, branch for branch. Time adds wrap as the
        // stock int adds do.
        match self.state {
            BinaryMoverState::Pos1 => {
                let at_ms = now_ms.wrapping_add(self.start_delay_ms);
                let update = self.set_state(BinaryMoverState::Moving1To2, at_ms);
                Activation::Move {
                    state: BinaryMoverState::Moving1To2,
                    at_ms,
                    update,
                }
            }
            BinaryMoverState::Pos2 => {
                // nextthink = level.time + wait; G_RunThink never runs
                // a think time <= 0, so that cancels the return.
                let return_at = now_ms.wrapping_add(self.wait_ms);
                self.return_at_ms = if return_at > 0 { Some(return_at) } else { None };
                Activation::HoldOpen {
                    return_at_ms: self.return_at_ms,
                }
            }
            BinaryMoverState::Moving2To1 | BinaryMoverState::Moving1To2 => {
                let total = self.duration_ms;
                let mut partial = now_ms.wrapping_sub(self.state_time_ms);
                if partial > total {
                    partial = total;
                }
                let at_ms = now_ms.wrapping_sub(total.wrapping_sub(partial));
                let next = if self.state == BinaryMoverState::Moving2To1 {
                    BinaryMoverState::Moving1To2
                } else {
                    BinaryMoverState::Moving2To1
                };
                let update = self.set_state(next, at_ms);
                Activation::Move {
                    state: next,
                    at_ms,
                    update,
                }
            }
        }
    }

    /// True when a moving mover's trajectory has run its full duration
    /// at `now_ms` (stock `level.time >= trTime + trDuration` on a
    /// `LinearStop`).
    pub fn has_arrived(&self, now_ms: i32) -> bool {
        // G_MoverTeam: TR_LINEAR_STOP and level.time >= trTime +
        // trDuration, the add wrapping as QVM int arithmetic does.
        matches!(
            self.state,
            BinaryMoverState::Moving1To2 | BinaryMoverState::Moving2To1
        ) && now_ms >= self.state_time_ms.wrapping_add(self.duration_ms)
    }

    /// Arrival only, for one part after a successful team push
    /// (stock `Reached_BinaryMover` inside `G_MoverTeam`): a mover
    /// that has run its own duration enters the position it was
    /// travelling to and reports the arrival. No return is scheduled
    /// here; in a team only the leader's return timer ever runs
    /// (stock `G_RunMover` returns before `G_RunThink` for a member),
    /// and a lone mover or leader gets its scheduling from
    /// [`Self::step`], which is this plus the return timer.
    fn arrive(&mut self, now_ms: i32, team_moved: bool, schedule_return: bool) -> MoverStep {
        let mut out = MoverStep::default();
        if team_moved && self.has_arrived(now_ms) {
            match self.state {
                BinaryMoverState::Moving1To2 => {
                    out.update = Some(self.set_state(BinaryMoverState::Pos2, now_ms));
                    out.arrival = Some(Arrival::Pos2);
                    if schedule_return {
                        // nextthink = level.time + wait, kept even
                        // when <= 0: the think rule in step() drops
                        // it, and a later activate() at Pos2
                        // reschedules it.
                        self.return_at_ms = Some(now_ms.wrapping_add(self.wait_ms));
                    }
                }
                BinaryMoverState::Moving2To1 => {
                    out.update = Some(self.set_state(BinaryMoverState::Pos1, now_ms));
                    out.arrival = Some(Arrival::Pos1);
                }
                _ => {}
            }
        }
        out
    }

    /// One server tick for a team member, after the game pushed the
    /// team: this part's own arrival on its own duration, and
    /// nothing else. A member never starts back on its own; the
    /// leader's [`Self::step`] return carries the `team_state` the
    /// game applies to it. Do not call this in a tick where the team
    /// push was skipped because the leader is stationary (module
    /// docs, Teams): stock does not run the member's reached then
    /// either.
    pub fn step_member(&mut self, now_ms: i32, team_moved: bool) -> MoverStep {
        self.arrive(now_ms, team_moved, false)
    }

    /// One server tick for a lone mover or a team leader, after the
    /// game pushed the team. `team_moved` is whether that push
    /// succeeded: only then does a mover that has run its duration
    /// arrive (stock `G_MoverTeam` calls `reached` only after a
    /// successful move). Arriving at position 2 schedules the return
    /// at `now + wait_ms`; arriving at position 1 schedules nothing.
    /// Then, whether or not the push succeeded, a due return starts
    /// toward position 1 at `now_ms` (stock `G_RunThink`: a think
    /// time `<= 0` never runs, so a return scheduled at or before
    /// time 0 is dropped) and `team_state` carries the
    /// `(Moving2To1, now_ms)` every member gets via `set_state`.
    /// Members use [`Self::step_member`] instead; calling this on a
    /// member would give it a return timer stock never runs.
    pub fn step(&mut self, now_ms: i32, team_moved: bool) -> MoverStep {
        // G_RunMover order: the team move (and Reached_BinaryMover on
        // success), then G_RunThink for ReturnToPos1.
        let mut out = self.arrive(now_ms, team_moved, true);
        // G_RunThink: thinktime <= 0 never runs; a due think is
        // cleared before it runs.
        if self.state == BinaryMoverState::Pos2
            && let Some(return_at) = self.return_at_ms
            && return_at > 0
            && return_at <= now_ms
        {
            self.return_at_ms = None;
            out.update = Some(self.set_state(BinaryMoverState::Moving2To1, now_ms));
            out.team_state = Some((BinaryMoverState::Moving2To1, now_ms));
        }
        out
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
        TrainMover {
            speed,
            leg: BinaryMover::new(MoverChannel::Origin, origin, origin, speed, 0),
            begin_at_ms: None,
        }
    }

    /// Stock `Reached_Train` for the next leg: leg speed (corner's, else
    /// the train's, at least 1), duration `length * 1000 / speed`
    /// truncated, and a duration under 1 becomes 1 and reports
    /// `instant = true` (stock hides such a train from clients; that is
    /// the game's call). Starts moving at `now_ms`, or, with a corner
    /// wait, holds stationary at `from` until `now + wait`.
    pub fn start_leg(&mut self, leg: TrainLeg, now_ms: i32) -> (MoverUpdate, bool) {
        // Reached_Train: corner speed else the train's, at least 1;
        // duration = length * 1000 / speed truncated; under 1 becomes
        // 1 and is instant. SetMoverState(MOVER_1TO2, now), then a
        // corner wait holds it stationary until Think_BeginMoving.
        let mut speed = if leg.speed != 0.0 {
            leg.speed
        } else {
            self.speed
        };
        if speed < 1.0 {
            speed = 1.0;
        }
        let length = deterministic_math::length(deterministic_math::sub(leg.to, leg.from));
        let mut duration = (length * 1000.0 / speed) as i32;
        let instant = duration < 1;
        if instant {
            duration = 1;
        }
        self.leg.channel = MoverChannel::Origin;
        self.leg.pos1 = leg.from;
        self.leg.pos2 = leg.to;
        self.leg.duration_ms = duration;
        self.leg.wait_ms = 0;
        self.begin_at_ms = None;
        // A wait whose think time is already due (negative wait)
        // begins in this same frame: stock Reached_Train sets the
        // think, then G_RunMover's G_RunThink runs it at once. A
        // think time <= 0 never runs, so that wait holds forever.
        let begin_at = now_ms.wrapping_add(leg.wait_ms);
        if leg.wait_ms != 0 && !(begin_at > 0 && begin_at <= now_ms) {
            // Stationary at the corner (stock sets TR_STATIONARY over
            // the 1TO2 trajectory; base and duration are the leg's).
            self.leg.state = BinaryMoverState::Pos1;
            self.leg.state_time_ms = now_ms;
            self.leg.return_at_ms = None;
            self.begin_at_ms = Some(begin_at);
            (
                MoverUpdate {
                    channel: MoverChannel::Origin,
                    trajectory: self.leg.trajectory(),
                },
                instant,
            )
        } else {
            (
                self.leg.set_state(BinaryMoverState::Moving1To2, now_ms),
                instant,
            )
        }
    }

    /// One server tick after the team push: a due corner wait begins
    /// the move (`LinearStop` from `now_ms`); a successful push past
    /// the leg's duration reports [`Arrival::LegEnd`]. A negative
    /// corner wait is already due and begins inside
    /// [`Self::start_leg`], the same frame, as stock's think does.
    pub fn step(&mut self, now_ms: i32, team_moved: bool) -> MoverStep {
        // Team move first (Reached_Train on a successful push past the
        // duration), then the think: Think_BeginMoving sets trTime =
        // now and TR_LINEAR_STOP, which is set_state(Moving1To2, now)
        // over the leg start_leg already stored. A begin time <= 0
        // never runs, per G_RunThink.
        let mut out = MoverStep::default();
        if team_moved && self.begin_at_ms.is_none() && self.leg.has_arrived(now_ms) {
            out.update = Some(self.leg.set_state(BinaryMoverState::Pos2, now_ms));
            out.arrival = Some(Arrival::LegEnd);
            return out;
        }
        if let Some(begin_at) = self.begin_at_ms
            && begin_at > 0
            && begin_at <= now_ms
        {
            self.begin_at_ms = None;
            out.update = Some(self.leg.set_state(BinaryMoverState::Moving1To2, now_ms));
        }
        out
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
        // SP_func_rotating: TR_LINEAR on apos, trDelta[axis] = speed,
        // trBase is the spawn angles, trTime is the spawn time the
        // game passes (stock leaves it at its zero-initialized value
        // until InitMover's stationary pos; the game chooses).
        let mut delta = [0.0; 3];
        delta[match self.axis {
            RotateAxis::Pitch => 0,
            RotateAxis::Yaw => 1,
            RotateAxis::Roll => 2,
        }] = self.speed;
        MoverUpdate {
            channel: MoverChannel::Angles,
            trajectory: Trajectory {
                kind: TrajectoryKind::Linear,
                time_ms: start_ms,
                duration_ms: 0,
                base: self.base_angles,
                delta,
            },
        }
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
        // SP_func_bobbing: trDuration = speed * 1000; trTime =
        // trDuration * phase; TR_SINE; trDelta[axis] = height.
        let duration_ms = (self.period_s * 1000.0) as i32;
        let mut delta = [0.0; 3];
        if let Some(lane) = delta.get_mut(self.axis) {
            *lane = self.height;
        }
        MoverUpdate {
            channel: MoverChannel::Origin,
            trajectory: Trajectory {
                kind: TrajectoryKind::Sine,
                time_ms: (duration_ms as f32 * self.phase) as i32,
                duration_ms,
                base: self.origin,
                delta,
            },
        }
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
        // SP_func_pendulum: length = fabs(mins[2]), at least 8;
        // freq = 1 / (M_PI * 2) * sqrt(gravity / (3 * length));
        // trDuration = 1000 / freq. M_PI is the f32 constant.
        let mut length = mins_z.abs();
        if length < 8.0 {
            length = 8.0;
        }
        let freq = 1.0 / (core::f32::consts::PI * 2.0)
            * deterministic_math::sqrt(gravity / (3.0 * length));
        (1000.0 / freq) as i32
    }

    /// The angles trajectory: `Sine`, `time = (period as f32 * phase) as
    /// i32`, `delta = [0, 0, swing_deg]`.
    pub fn update(&self) -> MoverUpdate {
        // SP_func_pendulum: apos TR_SINE, trTime = trDuration * phase,
        // trDelta[2] = speed, trBase is the spawn angles.
        MoverUpdate {
            channel: MoverChannel::Angles,
            trajectory: Trajectory {
                kind: TrajectoryKind::Sine,
                time_ms: (self.period_ms as f32 * self.phase) as i32,
                duration_ms: self.period_ms,
                base: self.base_angles,
                delta: [0.0, 0.0, self.swing_deg],
            },
        }
    }
}
