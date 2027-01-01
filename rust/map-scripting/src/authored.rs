//! Map-authored logic before validation: one intermediate form for
//! every source.
//!
//! Three sources feed [`AuthoredScript`], and all three are validated
//! by the same [`crate::MapScripting::load`]:
//!
//! - **Entity-lump bindings.** [`EntityBinding::from_pairs`] reads the
//!   crate's keys from one entity's key/value pairs (the game walks the
//!   lump, for example with `world-entities`, and numbers what it
//!   spawns): `targetname` (the groups the entity is in), `target` (the
//!   group its targets form), `scriptname` (the name companion bindings
//!   use), and `on_<event>` whose value names a sequence. Every other
//!   key is ignored: classnames, `wait`, `spawnflags` are the game's to
//!   read. Lump values never hold steps; there is no step syntax in a
//!   string, so the lump cannot grow a language.
//! - **The companion file** (optional, `maps/<map>.script.json` by
//!   [`companion_path`], read by the game through `contracts::Vfs`):
//!   registers, sequences and bindings as JSON data, format below.
//! - **Game-built sequences.** A game turning stock entities into
//!   behavior (a `target_delay` becomes "wait, then use targets") builds
//!   [`AuthoredSequence`]s in Rust with [`Origin::Game`]; its classname
//!   table stays in the game.
//!
//! # Companion format 1
//!
//! ```json
//! { "format": 1,
//!   "schema": [1, 0],
//!   "registers": [
//!     { "name": "stage", "scope": "global", "kind": "int",
//!       "initial": 0, "min": 0, "max": 3 },
//!     { "name": "flags", "scope": "entity", "kind": "bits" } ],
//!   "sequences": [
//!     { "name": "open_gate", "on_busy": "ignore", "steps": [
//!       { "call": "door_toggle", "args": { "speed": 200 } },
//!       { "wait_ms": 500 },
//!       { "wait_range": [100, 300] },
//!       { "wait_stock": [1.0, 0.5] },
//!       { "emit": "use", "to": "targets", "pick_one": false },
//!       { "emit": "opened", "to": { "group": "gate_lights" } },
//!       { "reg": "stage", "add": 1 },
//!       { "guard": { "reg": "stage", "ge": 3 }, "else": "abort" },
//!       { "guard": { "reg": "flags", "scope": "subject", "bit_set": 2 },
//!         "else": { "skip_to": "done" } },
//!       { "wait_while": { "reg": "stage", "lt": 2 } },
//!       { "branch_if": { "reg": "stage", "eq": 3 }, "to": "done" },
//!       { "label": "done" },
//!       { "halt": true } ] } ],
//!   "bindings": [
//!     { "entity": "gate1", "on": { "trigger": "open_gate" } },
//!     { "entity": null, "on": { "round_start": "intro" } } ] }
//! ```
//!
//! `entity` names a `scriptname` (first) or `targetname`; `null` binds
//! a map-global handler. Register `scope` defaults to `global` in a
//! step; `subject` reads the subject entity's row. Branches and
//! `skip_to` jump forward only, to a label later in the same sequence:
//! a sequence has no loops, so one pass through it is bounded by its
//! length. Repetition is an event a sequence emits to itself after a
//! wait, which the timer queue and the recursion cap bound.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{EntityNum, Vec3};

use crate::load::LoadDiagnostic;
use crate::schema::SchemaVersion;

/// The companion layout version this crate reads.
pub const COMPANION_FORMAT: u32 = 1;

/// The conventional companion path for a map name (`q3dm17` ->
/// `maps/q3dm17.script.json`). A game may read any path it likes.
pub fn companion_path(map: &str) -> String {
    let _ = map;
    todo!("fill 8a")
}

/// Where an authored item came from, for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Built by game code.
    Game,
    /// An entity in the lump: its lump index and the byte offset of the
    /// key (or the entity's opening brace) in the lump.
    Lump {
        entity_index: usize,
        byte_offset: usize,
    },
    /// A byte offset in the companion file.
    Companion { byte_offset: usize },
}

/// Which row a register step reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    /// The running sequence's subject entity.
    Subject,
}

/// A register declaration.
#[derive(Clone, Debug, PartialEq)]
pub struct RegisterDecl<'a> {
    pub name: Cow<'a, str>,
    /// `Global` is one value per map, `Subject` one per bound entity.
    pub scope: Scope,
    pub kind: RegisterKind,
    pub initial: i32,
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterKind {
    /// Bounded integer; `Add` saturates at the bounds.
    Int { min: i32, max: i32 },
    /// 32 independent bits; set, clear and whole-value set only.
    Bits,
}

/// A register operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegOp {
    Set(i32),
    Add(i32),
    SetBit(u8),
    ClearBit(u8),
}

/// A register test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pred {
    Eq(i32),
    Ne(i32),
    Lt(i32),
    Le(i32),
    Gt(i32),
    Ge(i32),
    BitSet(u8),
    BitClear(u8),
}

/// What a failed guard does.
#[derive(Clone, Debug, PartialEq)]
pub enum OnFail<'a> {
    Abort,
    SkipTo(Cow<'a, str>),
}

/// Whom an emitted event goes to.
#[derive(Clone, Debug, PartialEq)]
pub enum AuthoredTarget<'a> {
    /// The running sequence's subject.
    Subject,
    /// The activator, when there is one.
    Activator,
    /// The subject's `target` group (stock `G_UseTargets`).
    Targets,
    /// A named `targetname` group.
    Group(Cow<'a, str>),
    /// Map-global handlers.
    Global,
}

/// An argument value as authored; the schema decides what it must be.
#[derive(Clone, Debug, PartialEq)]
pub enum AuthoredArg<'a> {
    Int(i32),
    Float(f32),
    Bool(bool),
    /// An enum name, a `targetname` for `EntityRef`, or a label.
    Text(Cow<'a, str>),
    Vec3(Vec3),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AuthoredOp<'a> {
    Call {
        action: Cow<'a, str>,
        args: Vec<(Cow<'a, str>, AuthoredArg<'a>)>,
    },
    WaitMs(i32),
    /// Inclusive range drawn from the caller's PRNG.
    WaitRange {
        min_ms: i32,
        max_ms: i32,
    },
    /// The stock `(wait + random * crandom()) * 1000` delay, seconds,
    /// see [`crate::timer::stock_next_think`].
    WaitStock {
        wait_s: f32,
        random_s: f32,
    },
    Emit {
        to: AuthoredTarget<'a>,
        event: Cow<'a, str>,
        /// One member picked at random (stock `G_PickTarget`) instead
        /// of all of them.
        pick_one: bool,
    },
    Reg {
        scope: Scope,
        reg: Cow<'a, str>,
        op: RegOp,
    },
    Guard {
        scope: Scope,
        reg: Cow<'a, str>,
        pred: Pred,
        on_fail: OnFail<'a>,
    },
    BranchIf {
        scope: Scope,
        reg: Cow<'a, str>,
        pred: Pred,
        to: Cow<'a, str>,
    },
    WaitWhile {
        scope: Scope,
        reg: Cow<'a, str>,
        pred: Pred,
    },
    Label(Cow<'a, str>),
    Halt,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredStep<'a> {
    pub op: AuthoredOp<'a>,
    pub origin: Origin,
}

/// What an event does to a sequence already running for the same
/// handler (same sequence, same subject).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OnBusy {
    /// Start another cursor beside it.
    #[default]
    Parallel,
    /// Drop the new event (stock `multi_trigger` during its wait).
    Ignore,
    /// Cancel the running one and start over with the new activator
    /// (stock `target_delay` re-armed by a second use).
    Restart,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredSequence<'a> {
    pub name: Cow<'a, str>,
    pub on_busy: OnBusy,
    pub steps: Vec<AuthoredStep<'a>>,
    pub origin: Origin,
}

/// One event handler on an entity or the map.
#[derive(Clone, Debug, PartialEq)]
pub struct AuthoredHandler<'a> {
    pub event: Cow<'a, str>,
    pub sequence: Cow<'a, str>,
    pub origin: Origin,
}

/// An entity's routing names and handlers.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityBinding<'a> {
    pub entity: EntityNum,
    /// Stock maps give one; kept as a list for games that allow more.
    pub targetnames: Vec<Cow<'a, str>>,
    pub target: Option<Cow<'a, str>>,
    pub scriptname: Option<Cow<'a, str>>,
    pub handlers: Vec<AuthoredHandler<'a>>,
    pub origin: Origin,
}

impl<'a> EntityBinding<'a> {
    /// Reads the crate's keys from one entity's pairs in lump order.
    /// Keys compare ASCII case-insensitively (stock `Q_stricmp`); for a
    /// duplicate `target` or `scriptname` the last wins (the stock field
    /// table applies pairs in order), duplicate `on_<event>` keys all
    /// bind. Values that are not UTF-8 are reported, not guessed.
    pub fn from_pairs<I>(
        entity: EntityNum,
        entity_index: usize,
        byte_offset: usize,
        pairs: I,
    ) -> Result<EntityBinding<'a>, LoadDiagnostic>
    where
        I: IntoIterator<Item = (&'a [u8], &'a [u8])>,
    {
        let _ = (entity, entity_index, byte_offset);
        for _ in pairs {}
        todo!("fill 8a")
    }
}

/// A map's authored logic from every source, not yet validated.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AuthoredScript<'a> {
    /// The vocabulary version the companion was authored against;
    /// `None` for lump-only or game-built logic.
    pub requires: Option<SchemaVersion>,
    pub registers: Vec<RegisterDecl<'a>>,
    pub sequences: Vec<AuthoredSequence<'a>>,
    pub bindings: Vec<EntityBinding<'a>>,
    /// Companion bindings by name, resolved against `bindings`'
    /// `scriptname`/`targetname` at load: `(name or None for global,
    /// handlers)`.
    pub named_bindings: Vec<(Option<Cow<'a, str>>, Vec<AuthoredHandler<'a>>)>,
}

impl<'a> AuthoredScript<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads a companion document (format above) and appends its
    /// registers, sequences and bindings. Shape errors carry the byte
    /// offset of the offending value.
    pub fn add_companion(
        &mut self,
        bytes: &'a [u8],
        limits: crate::json::JsonLimits,
    ) -> Result<(), LoadDiagnostic> {
        let _ = (bytes, limits);
        todo!("fill 8a")
    }
}
