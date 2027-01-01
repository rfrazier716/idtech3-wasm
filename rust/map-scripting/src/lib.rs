//! Server-side map orchestration from typed game callbacks plus map
//! data: callbacks plus data, no interpreter.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it; a game with no
//! map-authored triggers or sequences (push-cube, a procedural shooter,
//! a game with its own scripting runtime) never names it, and the
//! engine does not know it exists. It runs on the server only: clients
//! see what its callbacks write into replicated entity state,
//! configstrings and events, and never run or predict a sequence.
//!
//! **Slice 8a, vocabulary and load** ([`schema`], [`registry`],
//! [`catalog`], [`json`], [`authored`], [`load`]):
//!
//! - [`ActionRegistry`] is the game's vocabulary, registered at
//!   startup: actions with typed parameter schemas ([`ActionSpec`],
//!   [`ParamKind`]) and handlers, aliases for renamed actions, and the
//!   event names the game emits, under a [`SchemaVersion`]. The crate
//!   registers nothing itself, so a map reaches only what the game
//!   wrote a typed handler for.
//! - [`BehaviorCatalog`] is that vocabulary as versioned, canonical
//!   JSON for authoring tools (Caulk), with no handlers in it.
//! - [`AuthoredScript`] gathers map logic from entity-lump key/value
//!   pairs ([`EntityBinding::from_pairs`]), an optional companion JSON
//!   file the game reads through `contracts::Vfs`, and sequences game
//!   code builds from stock entities. [`MapScripting::load`] resolves
//!   every name once, checks every argument against its schema, and
//!   reports every finding with its byte offset, failing under
//!   [`LoadPolicy::Strict`] or dropping the offending unit under
//!   [`LoadPolicy::Lenient`].
//!
//! **Slice 8b, runtime** ([`program`], [`runtime`], [`timer`]):
//!
//! - Routing: events to an entity, a `targetname` group or the map,
//!   dispatched synchronously in ascending entity order, with the
//!   stock `G_UseTargets` self-skip and `G_PickTarget` pick, and a
//!   recursion cap and per-emit budgets in place of stock's unbounded
//!   recursion.
//! - Time: exact due times in integer milliseconds, a stable timer
//!   queue, randomness only from the caller's [`ScriptRng`], and the
//!   stock wait arithmetic in `f32` for games reproducing stock maps.
//! - Registers: declared global and per-entity `i32` and bitmask
//!   registers in dense storage, saturating ops, guards, forward-only
//!   branches and `wait_while`.
//! - Sequences: cooperative cursors stepped under a per-tick budget;
//!   callbacks answer [`StepOutcome`] `Done`, `Pending` (call again
//!   next tick) or `Abort`; [`OnBusy`] decides preemption; callbacks
//!   queue detaches and emits instead of re-entering the runtime.
//!
//! What it refuses to be: a VM, an expression evaluator, a string
//! language, a loop construct, a host for Lua, Wasm or any other
//! runtime. What it refuses to decide, because it is game policy:
//! classnames and spawn tables, gametypes and teams, scoring, weapons,
//! HUD and objective layout, precaching, and which engine capabilities
//! a map may touch (none, unless the game wraps one in a typed action).
//! No contract is added for it; the engine exposes only
//! `World::map_entities()` and `Vfs::read()`, which the game calls.
//!
//! Deterministic: `no_std` plus `alloc`, no statics, no clocks, no hash
//! iteration; time and randomness come from the caller.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod authored;
pub mod catalog;
pub mod json;
pub mod load;
pub mod program;
pub mod registry;
pub mod runtime;
pub mod schema;
pub mod timer;

pub use authored::{
    AuthoredArg, AuthoredHandler, AuthoredOp, AuthoredScript, AuthoredSequence, AuthoredStep,
    AuthoredTarget, COMPANION_FORMAT, EntityBinding, OnBusy, OnFail, Origin, Pred, RegOp,
    RegisterDecl, RegisterKind, Scope, companion_path,
};
pub use catalog::{BehaviorCatalog, CATALOG_FORMAT, CatalogError};
pub use contracts::{EntityNum, Vec3};
pub use load::{
    DiagnosticKind, LoadDiagnostic, LoadError, LoadPolicy, LoadReport, RuntimeLimits, Severity,
};
pub use program::{GroupId, RegId, SequenceId, StrId};
pub use registry::{ActionHandler, ActionId, ActionRegistry, EventId, RegistryError, StepOutcome};
pub use runtime::{
    DispatchReport, EventTarget, GroupView, Invocation, MapScripting, RegisterError, ScriptCommand,
    ScriptCommands, ScriptEvent, TickReport,
};
pub use schema::{
    ActionSpec, ParamDefault, ParamKind, ParamSpec, ParamValue, SchemaVersion, ValidatedParams,
};
pub use timer::{ScriptRng, TimerQueue, draw_range, stock_clamp_random, stock_next_think};
