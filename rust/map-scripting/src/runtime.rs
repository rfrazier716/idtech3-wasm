//! The server-side runtime: routing, waits, registers and cursors.
//!
//! # Events and routing
//!
//! An event is an [`EventId`] the game declared in its registry, sent
//! to an [`EventTarget`]: one entity, a `targetname` group, or the
//! map-global handlers. Each receiving entity runs the handlers bound
//! to that event on it, in binding order (lump `on_<event>` keys, then
//! companion bindings in document order). A group is visited in
//! ascending entity number, the order stock `G_Find` scans entities
//! in. An entity with no handler for the event does nothing (stock: no
//! `use` function).
//!
//! An emit step targeting [`crate::program::Target::Targets`] is stock
//! `G_UseTargets`: every member of the subject's `target` group except
//! the subject itself (stock "Entity used itself" is skipped and
//! counted), and the fan-out stops if the subject is detached during
//! it (stock returns when `!ent->inuse`). With `pick_one` it is stock
//! `G_PickTarget`: one of the first 32 members, `draw % n` from the
//! caller's PRNG, the subject not excluded.
//!
//! # Synchronous dispatch and the cycle guard
//!
//! Dispatch is synchronous, as stock `use` calls are: a handler's
//! sequence starts at once and runs inside the emit until it yields
//! (a wait, a `Pending` action, a `wait_while` that holds) or ends;
//! then the emitting step continues. An emit made while a dispatch is
//! running is one level deeper. Past
//! [`RuntimeLimits::max_recursion_depth`] the emit is dropped and
//! counted, the sequence that made it continues, and nothing
//! overflows: stock's `A -> B -> A` relay loop, which recursed until
//! the stack died, runs `max_recursion_depth` levels and stops. Every
//! top-level emit also caps the handlers it may start and the steps
//! they may run, so a wide fan-out under the depth cap stays bounded.
//!
//! # Cursors, yielding, preemption
//!
//! A started handler is a cursor: sequence, step index, subject,
//! activator. [`MapScripting::tick`] resumes cursors whose wait is due
//! (`due <= time`), cursors that answered `Pending` last tick (the same
//! call is made again), and cursors in `wait_while` (the predicate is
//! re-tested), in `(ready time, start order)` order, until each yields
//! or ends or [`RuntimeLimits::max_steps_per_tick`] is spent; unspent
//! cursors keep their place and go first next tick. A wait always
//! yields, `wait_ms 0` included: it resumes on the next tick, like a
//! stock think set to `level.time`. A sequence's [`OnBusy`] decides
//! what an event does when a cursor of the same sequence and subject
//! is alive: run beside it, be ignored, or cancel and restart it.
//!
//! # Re-entrancy
//!
//! Callbacks get the game context and an [`Invocation`], never the
//! runtime. What a callback wants of the runtime (detach an entity the
//! callback removed, emit an event) it queues on
//! [`Invocation::commands`]; the queue runs right after the callback
//! returns, in order, before the next step. [`MapScripting::detach_entity`]
//! cancels the entity's cursors and waits, clears it as the activator
//! of other cursors (they continue with none), removes it from its
//! groups and drops its register row.

use alloc::vec::Vec;

use contracts::EntityNum;

use crate::authored::{AuthoredScript, OnBusy};
use crate::load::{LoadError, LoadPolicy, LoadReport, RuntimeLimits};
use crate::program::{
    CompiledSequence, GroupId, ParamSlice, RegId, RegisterInfo, SequenceId, StepOp, StringPool,
};
use crate::registry::{ActionRegistry, EventId};
use crate::schema::{ParamValue, ValidatedParams};
use crate::timer::{ScriptRng, TimerQueue};

/// Where a game-side emit goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventTarget {
    Entity(EntityNum),
    Group(GroupId),
    /// Map-global handlers.
    Global,
}

/// One event to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptEvent {
    pub target: EventTarget,
    pub event: EventId,
    /// Whoever set it off; carried to every handler it starts.
    pub activator: Option<EntityNum>,
}

/// A command a callback queues for the runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptCommand {
    Detach(EntityNum),
    Emit(ScriptEvent),
}

/// The deferred-command queue a callback writes to.
#[derive(Clone, Debug, Default)]
pub struct ScriptCommands {
    queue: Vec<ScriptCommand>,
}

impl ScriptCommands {
    pub fn detach(&mut self, entity: EntityNum) {
        self.queue.push(ScriptCommand::Detach(entity));
    }

    pub fn emit(&mut self, event: ScriptEvent) {
        self.queue.push(ScriptCommand::Emit(event));
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

/// Read-only group membership, for callbacks with `EntityRef` params.
#[derive(Clone, Copy, Debug)]
pub struct GroupView<'a> {
    groups: &'a [Vec<EntityNum>],
}

impl<'a> GroupView<'a> {
    /// Members in ascending entity number; empty for an unknown id.
    pub fn members(&self, group: GroupId) -> &'a [EntityNum] {
        self.groups
            .get(group.0 as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// One action call, as a callback sees it.
pub struct Invocation<'a> {
    /// The entity the handler is bound to; `None` for map-global.
    pub subject: Option<EntityNum>,
    /// Whoever set the chain off (the player in the trigger), carried
    /// through emits and waits; `None` once detached.
    pub activator: Option<EntityNum>,
    pub params: ValidatedParams<'a>,
    pub time_ms: i32,
    pub groups: GroupView<'a>,
    pub commands: &'a mut ScriptCommands,
}

/// What one top-level emit did. Counts include nested emits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DispatchReport {
    /// Handlers started.
    pub started: u32,
    /// Steps run before the started cursors yielded.
    pub steps: u32,
    /// Emits dropped at the recursion cap.
    pub depth_capped: u32,
    /// Handlers not started at `max_dispatch_per_emit`.
    pub dispatch_capped: u32,
    /// Cursors left mid-run at `max_steps_per_emit`; they resume on
    /// the next tick.
    pub step_capped: u32,
    /// Events dropped by [`OnBusy::Ignore`].
    pub busy_ignored: u32,
    /// Cursors cancelled by [`OnBusy::Restart`].
    pub restarted: u32,
    /// `Targets` fan-outs that skipped the subject itself.
    pub self_skipped: u32,
    /// Starts dropped because `max_active` cursors were alive.
    pub active_full: u32,
    /// Fan-outs cut short because their subject was detached.
    pub source_detached: u32,
}

/// What one tick did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    pub resumed: u32,
    pub steps: u32,
    pub finished: u32,
    pub aborted: u32,
    /// True when `max_steps_per_tick` stopped the tick with ready
    /// cursors left.
    pub budget_exhausted: bool,
    /// Emits the resumed cursors made.
    pub dispatch: DispatchReport,
}

/// Why a game-side register write was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterError {
    UnknownRegister,
    /// An entity register for an entity with no row.
    UnboundEntity,
    OutOfRange,
}

/// What a cursor waits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(dead_code, reason = "scaffold: constructed by the 8b runtime fill")]
enum Wait {
    /// Ready now (just started, or mid-run when a budget ran out).
    Ready,
    /// In the timer queue until its due time.
    Until,
    /// Re-call the same action next tick.
    Pending,
    /// Re-test the `wait_while` step next tick.
    While,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    sequence: SequenceId,
    step: u16,
    subject: Option<EntityNum>,
    activator: Option<EntityNum>,
    /// Start order, the tie-break everywhere.
    order: u32,
    wait: Wait,
    live: bool,
}

/// One bound entity's compiled routing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Bound {
    entity: EntityNum,
    target: Option<GroupId>,
    /// `(event, sequence)` in binding order.
    handlers: Vec<(EventId, SequenceId)>,
    /// Start of this entity's row in `entity_regs`.
    reg_row: u32,
}

/// One map's compiled logic and its live state. Game-owned: built in
/// `ServerGame::init`, ticked in `ServerGame::frame`, reset on an
/// in-place restart, dropped at shutdown. Owns copies of everything it
/// needs; it borrows nothing from the lump or the companion file.
pub struct MapScripting {
    limits: RuntimeLimits,
    strings: StringPool,
    sequences: Vec<CompiledSequence>,
    steps: Vec<StepOp>,
    params: Vec<ParamValue>,
    group_names: Vec<crate::program::StrId>,
    /// Members per group, ascending entity number.
    groups: Vec<Vec<EntityNum>>,
    /// Sorted by entity number.
    bound: Vec<Bound>,
    global_handlers: Vec<(EventId, SequenceId)>,
    global_regs: Vec<RegisterInfo>,
    entity_regs_info: Vec<RegisterInfo>,
    global_values: Vec<i32>,
    entity_values: Vec<i32>,
    cursors: Vec<Cursor>,
    timers: TimerQueue<u32>,
    commands: ScriptCommands,
    next_order: u32,
}

impl MapScripting {
    /// Compiles `script` against `registry` under `policy` (see
    /// [`crate::load`]).
    pub fn load<Ctx>(
        registry: &ActionRegistry<Ctx>,
        script: &AuthoredScript<'_>,
        policy: LoadPolicy,
        limits: RuntimeLimits,
    ) -> Result<(MapScripting, LoadReport), LoadError> {
        let _ = (registry, script, policy, limits);
        todo!("fill 8a: resolve, validate, lay out dense tables")
    }

    pub fn limits(&self) -> RuntimeLimits {
        self.limits
    }

    /// A group by `targetname`, ASCII case-insensitive (stock
    /// `G_Find` uses `Q_stricmp`).
    pub fn group(&self, name: &[u8]) -> Option<GroupId> {
        let _ = (name, &self.group_names, &self.strings);
        todo!("fill 8a")
    }

    /// Members in ascending entity number.
    pub fn members(&self, group: GroupId) -> &[EntityNum] {
        self.group_view().members(group)
    }

    pub fn sequence(&self, name: &[u8]) -> Option<SequenceId> {
        let _ = (name, &self.sequences);
        todo!("fill 8a")
    }

    /// A register by name; entity-scope registers shadow nothing, the
    /// names are unique across both scopes.
    pub fn register(&self, name: &[u8]) -> Option<RegId> {
        let _ = (name, &self.global_regs, &self.entity_regs_info);
        todo!("fill 8a")
    }

    /// A register's value: `entity` is ignored for a global register
    /// and required for an entity one.
    pub fn read_register(&self, reg: RegId, entity: Option<EntityNum>) -> Option<i32> {
        let _ = (reg, entity, &self.global_values, &self.entity_values);
        todo!("fill 8b")
    }

    /// Game-side write (a constructible finished): bounds checked,
    /// never saturated, so a game bug surfaces.
    pub fn write_register(
        &mut self,
        reg: RegId,
        entity: Option<EntityNum>,
        value: i32,
    ) -> Result<(), RegisterError> {
        let _ = (reg, entity, value);
        todo!("fill 8b")
    }

    /// Binds an entity spawned after load (by the game, mid-map) to
    /// existing groups and handlers. Names nothing at load mentioned
    /// are ignored (no one can target them). Rebinding an entity
    /// replaces its binding.
    pub fn bind_entity(&mut self, binding: &crate::authored::EntityBinding<'_>) -> LoadReport {
        let _ = (binding, &self.bound);
        todo!("fill 8b")
    }

    /// Forgets an entity: cancels its cursors and waits, clears it as
    /// an activator, removes it from groups, drops its register row.
    /// Safe mid-dispatch from a callback through
    /// [`ScriptCommands::detach`]; a direct call between ticks is safe
    /// too. Unknown entities are a no-op.
    pub fn detach_entity(&mut self, entity: EntityNum) {
        let _ = (entity, &mut self.cursors);
        todo!("fill 8b")
    }

    /// In-place round restart: registers back to their initial values,
    /// every cursor and wait dropped, bindings and groups kept. The game
    /// re-emits whatever starts its round.
    pub fn reset(&mut self, time_ms: i32) {
        let _ = (time_ms, &mut self.timers, self.next_order);
        todo!("fill 8b")
    }

    /// Live cursors.
    pub fn active(&self) -> usize {
        self.cursors.iter().filter(|c| c.live).count()
    }

    /// Sends `event` to `target`, starting and running handlers
    /// synchronously (see module docs).
    pub fn emit_event<Ctx, R: ScriptRng>(
        &mut self,
        registry: &mut ActionRegistry<Ctx>,
        ctx: &mut Ctx,
        event: ScriptEvent,
        time_ms: i32,
        rng: &mut R,
    ) -> DispatchReport {
        let _ = (registry, ctx, event, time_ms, rng);
        let _ = (&self.global_handlers, &mut self.commands);
        todo!("fill 8b")
    }

    /// One server tick at `time_ms`: resumes ready cursors under the
    /// step budget (see module docs).
    pub fn tick<Ctx, R: ScriptRng>(
        &mut self,
        registry: &mut ActionRegistry<Ctx>,
        ctx: &mut Ctx,
        time_ms: i32,
        rng: &mut R,
    ) -> TickReport {
        let _ = (registry, ctx, time_ms, rng);
        todo!("fill 8b")
    }

    fn group_view(&self) -> GroupView<'_> {
        GroupView {
            groups: &self.groups,
        }
    }

    #[expect(dead_code, reason = "scaffold: read by the 8b runtime fill")]
    fn params(&self, slice: ParamSlice) -> ValidatedParams<'_> {
        ValidatedParams {
            values: &self.params[slice.start as usize..slice.start as usize + slice.len as usize],
            strings: &self.strings,
        }
    }

    #[expect(dead_code, reason = "scaffold: read by the 8b runtime fill")]
    fn on_busy(&self, seq: SequenceId) -> OnBusy {
        let s = &self.sequences[seq.0 as usize];
        let _ = (s.first_step, s.len, &self.steps, s.name);
        s.on_busy
    }
}
