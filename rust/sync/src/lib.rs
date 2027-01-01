//! Replication mechanism a networked game runs above the engine's raw
//! snapshots: deterministic trajectories, predictable event rings, a
//! two-snapshot interpolation timeline, and client prediction replay.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it. Every value here is a
//! plain struct the game owns: a server game keeps a [`Trajectory`]
//! and a [`PredictableEventRing`] inside its own entity and player
//! records; a client game keeps a [`SnapshotTimeline`] and one or more
//! [`PredictionBuffer`]s in its session state and drops them when the
//! session ends. A game that never names this crate is still a
//! complete game: it reads `Snapshots::current` directly, as push-cube
//! does, and the engine does not know this crate exists.
//!
//! What it provides:
//!
//! - trajectory position and velocity at a time, for stationary,
//!   interpolated, linear, linear-stop, sine, gravity (acceleration
//!   supplied by the game) and nonlinear-stop motion
//!   ([`Trajectory::position_at`], [`Trajectory::velocity_at`]);
//! - a fixed-capacity event ring with a wrapping sequence, so a client
//!   fires each predicted or authoritative event once and sees gaps
//!   ([`PredictableEventRing`], [`mispredicted`]);
//! - a snapshot timeline over `contracts::Snapshots` that walks the
//!   host's ring, keeps the previous and next snapshot, computes the
//!   interpolation fraction, and reports PVS enter and leave,
//!   transitions and discontinuities ([`SnapshotTimeline`],
//!   [`SnapEvent`]);
//! - prediction replay of unacknowledged usercmds through a game step
//!   closure, with a saved-state cache that skips replay when the
//!   server agrees, and decay of the visible prediction error
//!   ([`PredictionBuffer`], [`ErrorDecay`]).
//!
//! What it refuses to decide, because it is game policy or engine
//! capability: which wire words hold an entity's number, teleport bit,
//! origin or command time (the game decodes its own structs from the
//! borrowed words and hands this crate keys and states); what counts as
//! an unacceptable prediction error or a visible one (caller
//! predicates); item pickup, jump pad, weapon fire and projectile nudge
//! prediction; demo and follow-camera interpolation switches; how many
//! states a client predicts (a game piloting a vehicle keeps two
//! buffers); and snapshot storage, delta decompression and transport,
//! which are the engine's. It never interprets `EntityWords` or
//! `PlayerWords`.
//!
//! Fallible closures follow the movement convention: every closure a
//! primitive calls returns `Result<_, E>`, an `Err` stops the primitive
//! and comes back as is, and the primitive has then not changed any
//! state it was handed or holds. Predicates that cannot fail return
//! plain values.
//!
//! Known gap: client prediction of a world-colliding character needs a
//! collision trace on `contracts::SessionCtx`, which the contracts do
//! not have. [`PredictionBuffer`] takes any step closure, so prediction
//! without world collision works over current contracts; tests drive it
//! with a fake step. Adding the trace is a contract change, not this
//! crate's.
//!
//! Deterministic: `no_std`, no allocation, no statics, no clocks or
//! randomness. Time is an argument; the same inputs and the same
//! closure answers give the same bits on every target. Trigonometry and
//! the exponential decay go through [`math`], which is written here
//! from `+ - * /` steps in a fixed order, because `core` has no float
//! transcendentals.
#![no_std]
#![forbid(unsafe_code)]

pub mod events;
pub mod math;
pub mod predict;
pub mod timeline;
pub mod trajectory;

pub use contracts::{EntityNum, SnapshotView, Snapshots, UserCmd, Vec3};
pub use events::{Drain, PredictableEventRing, mispredicted};
pub use predict::{ErrorDecay, PredictFrame, PredictionBuffer, PredictionReport, ReplayStart};
pub use timeline::{
    EntityKey, SnapEvent, SnapRef, SnapshotKey, SnapshotTimeline, SnapshotWindow, TimelineError,
};
pub use trajectory::{Trajectory, TrajectoryKind};
