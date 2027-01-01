//! The build-time action and event registry.
//!
//! The game registers every action a map may call, with its schema and
//! its handler, and every event name its code emits, once at startup.
//! Nothing is registered by the crate: there is no built-in action, so
//! there is no built-in way for a map to reach `Commands`, `Cvars`,
//! `Net` or entity fields. A game exposes only what it wrote a typed
//! handler for.
//!
//! Identity is dense and stable for one registry: [`ActionId`] and
//! [`EventId`] are registration order. Names are kept for load-time
//! resolution and the catalog only; the runtime never compares names.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::catalog::BehaviorCatalog;
use crate::runtime::Invocation;
use crate::schema::{ActionSpec, SchemaVersion};

/// A registered action, in registration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActionId(pub u16);

/// A registered event name, in registration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventId(pub u16);

/// What a step of a sequence reports back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    /// The step finished; the sequence moves on in the same tick.
    Done,
    /// Not finished: the sequence yields and this same call is made
    /// again on the next tick (a mover still travelling).
    Pending,
    /// The sequence ends here; later steps do not run.
    Abort,
}

/// A game callback. `ctx` is the game's own state; the invocation
/// carries the subject, activator, validated parameters, time, the
/// target-group view and a queue for deferred script commands.
pub trait ActionHandler<Ctx> {
    fn invoke(&mut self, ctx: &mut Ctx, call: &mut Invocation<'_>) -> StepOutcome;
}

impl<Ctx, F> ActionHandler<Ctx> for F
where
    F: FnMut(&mut Ctx, &mut Invocation<'_>) -> StepOutcome,
{
    fn invoke(&mut self, ctx: &mut Ctx, call: &mut Invocation<'_>) -> StepOutcome {
        self(ctx, call)
    }
}

/// Why a registration was refused. Registration is game code at build
/// time, so these are programming errors the game surfaces at startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// The name is already an action, an alias or (for events) an event.
    DuplicateName(&'static str),
    /// A name outside `[a-z0-9_]`, empty, or longer than 64 bytes.
    BadName(&'static str),
    /// Two parameters of one action share a name.
    DuplicateParam {
        action: &'static str,
        param: &'static str,
    },
    /// `min > max`, a non-finite float bound, an empty enum, a default
    /// of the wrong kind or out of range, or `Str` with `max_len` 0.
    BadParam {
        action: &'static str,
        param: &'static str,
    },
    /// More than `u16::MAX` actions or events.
    Full,
    /// An alias names an action that is not registered.
    UnknownAliasTarget(&'static str),
}

/// One registered action: its spec and handler.
struct Entry<Ctx> {
    spec: ActionSpec,
    #[expect(dead_code, reason = "scaffold: called by the 8b runtime fill")]
    handler: Box<dyn ActionHandler<Ctx>>,
}

/// The game's action and event vocabulary. Game-owned, built once at
/// startup, borrowed by [`crate::MapScripting::load`] and mutably by
/// the runtime (handlers are `FnMut`).
pub struct ActionRegistry<Ctx> {
    version: SchemaVersion,
    actions: Vec<Entry<Ctx>>,
    /// `(alias, target, since)`: an old name kept for maps authored
    /// before `since` renamed it.
    aliases: Vec<(&'static str, ActionId, SchemaVersion)>,
    events: Vec<&'static str>,
}

impl<Ctx> ActionRegistry<Ctx> {
    pub fn new(version: SchemaVersion) -> Self {
        ActionRegistry {
            version,
            actions: Vec::new(),
            aliases: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn version(&self) -> SchemaVersion {
        self.version
    }

    /// Adds an action; its id is the registration index.
    pub fn register<H: ActionHandler<Ctx> + 'static>(
        &mut self,
        spec: ActionSpec,
        handler: H,
    ) -> Result<ActionId, RegistryError> {
        let _ = (spec, handler);
        todo!("fill 8a: validate name and params, reject duplicates, push Entry")
    }

    /// Keeps `old` resolving to `target` for maps authored before
    /// `since`. A map using it loads with a deprecation warning.
    pub fn alias(
        &mut self,
        old: &'static str,
        target: &'static str,
        since: SchemaVersion,
    ) -> Result<(), RegistryError> {
        let _ = (old, target, since, &self.aliases);
        todo!("fill 8a")
    }

    /// Declares an event name the game's code emits (`death`,
    /// `trigger`, `built`). Maps bind handlers to declared events only.
    pub fn declare_event(&mut self, name: &'static str) -> Result<EventId, RegistryError> {
        let _ = (name, &self.events);
        todo!("fill 8a")
    }

    /// The action for a name or alias, with the alias's `since` when
    /// the name is an alias.
    pub fn resolve(&self, name: &[u8]) -> Option<(ActionId, Option<SchemaVersion>)> {
        let _ = name;
        todo!("fill 8a: exact, case-sensitive")
    }

    pub fn event(&self, name: &[u8]) -> Option<EventId> {
        let _ = name;
        todo!("fill 8a")
    }

    pub fn spec(&self, id: ActionId) -> Option<&ActionSpec> {
        self.actions.get(id.0 as usize).map(|e| &e.spec)
    }

    pub fn event_name(&self, id: EventId) -> Option<&'static str> {
        self.events.get(id.0 as usize).copied()
    }

    pub fn action_count(&self) -> usize {
        self.actions.len()
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    /// The pure-data description of this vocabulary for authoring
    /// tools (Caulk's pack manifest).
    pub fn export_catalog(&self) -> BehaviorCatalog {
        todo!("fill 8a: specs, aliases and events in id order")
    }

    #[expect(dead_code, reason = "scaffold: called by the 8b runtime fill")]
    pub(crate) fn invoke(
        &mut self,
        id: ActionId,
        ctx: &mut Ctx,
        call: &mut Invocation<'_>,
    ) -> StepOutcome {
        let entry = &mut self.actions[id.0 as usize];
        entry.handler.invoke(ctx, call)
    }
}
