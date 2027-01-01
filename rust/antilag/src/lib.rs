//! Server-side entity history and backward reconciliation: the
//! mechanism a game runs to trace a shot against where its targets
//! were when the shooter saw them, then put every target back.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it. A server game keeps one
//! [`HistoryTable`] in its own state, sized when the game starts,
//! records each lag-compensated entity into it at the end of every
//! tick, and drops it with the map. A game without lag-compensated
//! hitscan never names this crate and is still a complete game; the
//! engine does not know it exists.
//!
//! What it provides:
//!
//! - a per-slot history ring of timestamped game-defined samples `S`,
//!   with a game-supplied discontinuity epoch and an explicit reset for
//!   spawn, respawn and teleport, so a target is never rewound to a
//!   ghost at a place it left ([`HistoryTable::record`],
//!   [`HistoryTable::reset`], [`HistoryTable::clear`]);
//! - a sandwich search that finds the two samples around a target time
//!   and interpolates between them through the game's own
//!   [`Interpolate`] (stock `start + frac * (end - start)` arithmetic is
//!   [`lerp`] and [`lerp_vec3`]), clamping at the ends of the history
//!   and saying which case answered ([`HistoryTable::sample_at`],
//!   [`SampleKind`]);
//! - range and ray-corridor culling of candidates against the rewound
//!   sample's bounds, so targets nowhere near the shot are not rewound
//!   at all ([`Cull`], [`RangeFilter`], [`CorridorFilter`], [`Bounded`]);
//! - a per-request exclusion list, for targets the shooter's own
//!   current-frame movement touched, which must stay where they are so
//!   rewinding cannot clip them through the shooter
//!   ([`RewindRequest::exclude`]);
//! - a scoped rewind that backs up each touched target's present state
//!   once, applies rewound states through the game's closure, runs the
//!   game's query, and restores every touched target through the
//!   game's closure however the query ends: normally, with an error,
//!   after further rewinds inside it (nested, multi-pellet), or after
//!   it changed the world itself (piercing) ([`HistoryTable::with_rewound`],
//!   [`Rewound`]).
//!
//! What it refuses to decide, because it is game policy: which
//! weapons, attacks or players are lag-compensated; the target time
//! (ping, time nudge and rewind clamps are the game's arithmetic; the
//! game passes `target_time_ms`); which entities are candidates (teams,
//! spectators, the dead, the invulnerable and bots are filtered by the
//! game before it builds the candidate list); and what a hit does. It
//! never traces, never touches an engine entity and never assumes a
//! hit shape: the game's `apply` and `restore` closures write entities
//! through `contracts::World::set_entity` and `link` (and, for posed
//! hitboxes, whatever the engine's hit-shape capability links), and the
//! game's query traces through `World::trace`. It never reads wire
//! words.
//!
//! Slots are the game's indices: a seat index, an entity number, or a
//! dense index of the game's own. The crate never maps them to entities;
//! the closures get the slot back and the game knows what it names.
//!
//! Fallible closures follow the movement convention: every closure a
//! primitive calls returns `Result<_, E>`, and an `Err` stops the
//! primitive and comes back. Table operations change nothing on an
//! error. A rewind changes the game's world by design, so its error
//! contract is stronger and different: on every exit, every target it
//! touched has been handed to `restore` (details in [`rewind`]).
//!
//! Deterministic: `no_std`, no statics, no clocks or randomness, no
//! transcendentals or square roots (culling compares squared distances
//! and slab intervals). Time is an argument and is ordered by wrapping
//! subtraction, so history survives `i32` server time wrap. The same
//! inputs and closure answers give the same bits on every target.
//! Allocation happens only in [`HistoryTable::new`]: rings and the
//! rewind backup are sized there and never grow.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod cull;
pub mod history;
pub mod rewind;

pub use contracts::Vec3;
pub use cull::{Bounded, CorridorFilter, Cull, RangeFilter};
pub use history::{
    AntilagError, HistoryTable, Interpolate, Sample, SampleKind, Sampled, lerp, lerp_vec3,
};
pub use rewind::{RewindError, RewindRequest, Rewound, WithRewoundError};
