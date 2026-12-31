//! Map entities and kinematic brush movers over game-owned state.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it; a game without Q3 BSP
//! entity lumps or brush movers (push-cube, a procedural world) never
//! names it, and the engine does not know it exists.
//!
//! **Slice 5a, parsing and pure kinematics** ([`lump`], [`field`],
//! [`targets`], [`rider`], [`aim`]):
//!
//! - [`parse_entity_lump`] walks the `{ "key" "value" }` blocks of
//!   `contracts::World::map_entities()` without copying: every
//!   [`EntityRecord`] and [`FieldValue`] borrows the lump. The stock
//!   tokenizer's rules (comments, quoting, the 1023-byte token cap, the
//!   first-character brace tests) are kept; malformed input ends the
//!   walk with a [`LumpFault`], never a panic.
//! - [`FieldValue`] reads a value two ways: `*_stock` transcribes the
//!   QVM `bg_lib.c` `atoi`/`atof`/`sscanf` the stock game used (never
//!   fails, quirks kept), `*_strict` rejects anything that is not a
//!   clean number. [`movedir_from_angles`] is the stock `G_SetMovedir`.
//! - [`TargetIndex`] answers `targetname` lookups in insertion order.
//! - [`mover_rider_delta`] is the one rider transform the stock server
//!   pushing and client prediction each copied.
//! - [`aim_at_apex`] is the stock jump-pad launch solver, with its
//!   degenerate inputs reported instead of producing NaN.
//!
//! **Slice 5b, movers and pushing** ([`mover`], [`push`]):
//!
//! - [`BinaryMover`] (doors, plats, buttons, and rotating doors on the
//!   angles channel), [`TrainMover`], [`Rotator`], [`Bobber`] and
//!   [`Pendulum`] are plain state the game stores per brush entity.
//!   They emit [`MoverUpdate`]s carrying a `sync::Trajectory` for the
//!   game to write into its replicated entity state, and report
//!   arrivals as [`Arrival`]s. Time is integer server milliseconds.
//! - [`try_push_mover_team`] moves a team of mover parts atomically
//!   through the game's [`PushWorld`]: riders and obstructed entities
//!   are pushed, and if any part is blocked every pushed entity and
//!   every moved part is restored in reverse order before
//!   [`PushBlocked`] is returned.
//!
//! What it refuses to decide, because it is game policy: entity
//! representation (no `gentity_t`, no arena), gametype spawn filters,
//! classname registries and spawn dispatch, what a blocked mover does
//! (reverse, crush, damage, detonate), team-only or locked doors,
//! destructibles, which entity kinds are pushable, trigger volumes and
//! their behavior, sounds, and map scripting (#212).
//!
//! Deterministic: `no_std` plus `alloc`, no statics, no clocks or
//! randomness. Trigonometry, square roots and the stock angle
//! conventions are the shared [`deterministic_math`] foundation's;
//! trajectories and their evaluation are `sync`'s, so the server's
//! movers and the client's prediction evaluate one implementation.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod aim;
pub mod field;
pub mod lump;
pub mod mover;
pub mod push;
pub mod rider;
pub mod targets;

pub use aim::{AimFault, aim_at_apex};
pub use contracts::{EntityNum, Vec3};
pub use field::{FieldError, FieldValue, angles_stock, movedir_from_angles};
pub use lump::{
    EntityLump, EntityRecord, LumpFault, LumpLimits, Pairs, parse_entity_lump,
    parse_entity_lump_with,
};
pub use mover::{
    Activation, Arrival, BinaryMover, BinaryMoverState, Bobber, MoverChannel, MoverStep,
    MoverUpdate, Pendulum, RotateAxis, Rotator, TrainLeg, TrainMover,
};
pub use push::{
    BlockResponse, Candidate, MoverDelta, PushBlocked, PushScratch, PushWorld, SweepBounds,
    hold_trajectory, sweep_bounds, try_push_mover_team,
};
pub use rider::{RiderDelta, mover_rider_delta};
pub use sync::{Trajectory, TrajectoryKind};
pub use targets::TargetIndex;
