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
//! yields, `wait_ms 0` included: it resumes on the next tick, never
//! the tick that took it. That is a deliberate divergence from
//! stock, where a think set to `level.time` earlier in a frame fires
//! in that same frame's `G_RunFrame`; here the rule is uniform for
//! every wait kind, so a zero-delay chain cannot spin inside one
//! tick. A sequence's [`OnBusy`] decides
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

use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use contracts::EntityNum;

use crate::authored::{
    AuthoredOp, AuthoredScript, AuthoredTarget, OnBusy, Origin, Pred, RegOp, RegisterKind, Scope,
};
use crate::load::{DiagnosticKind, LoadError, LoadPolicy, LoadReport, RuntimeLimits, Severity};
use crate::program::{
    CompiledSequence, GroupId, ParamSlice, RegId, RegisterInfo, SequenceId, StepOp, StrId,
    StringPool, Target,
};
use crate::registry::{ActionRegistry, EventId};
use crate::schema::{ParamDefault, ParamKind, ParamValue, ValidatedParams};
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
    /// Dispatch depth this cursor runs at; reset to 0 on tick resume.
    depth: u16,
    /// Ready time for tick ordering (due time, or start time).
    ready_at: i32,
    /// Tick sequence when the current wait was taken; a wait taken
    /// during tick N (or after it) is eligible on tick N+1 at the
    /// earliest, so `wait_ms 0` and `Pending` never re-enter the
    /// tick that produced them.
    wait_tick: u64,
    /// Bumped every time the slot is reused, so a queued
    /// `Work::Cursor` for a previous occupant cannot run (or
    /// double-count a budget cap against) its replacement.
    generation: u32,
}

/// One unit of synchronous work. Dispatch is an explicit stack, not
/// call recursion, so the recursion cap (a `u8`, at most 255) bounds
/// heap frames instead of the native stack.
enum Work {
    /// Run this cursor (slot, generation) until it yields, ends, or
    /// emits; a generation mismatch means the slot was reused and
    /// the queued work is stale.
    Cursor(usize, u32),
    Dispatch(DispatchFrame),
    /// Commands a callback queued, in order, before the next step.
    Commands(Vec<ScriptCommand>, usize, u16),
}

enum Recipients {
    /// One entity, or `None` for the map-global handlers.
    Single(Option<EntityNum>),
    /// Group members in ascending entity number, resuming after
    /// `last`. `source` is the `Targets` fan-out subject: it is
    /// skipped itself and the fan-out stops if it is detached.
    Group {
        group: GroupId,
        last: Option<EntityNum>,
        source: Option<EntityNum>,
    },
}

struct DispatchFrame {
    recipients: Recipients,
    event: EventId,
    activator: Option<EntityNum>,
    depth: u16,
    /// Current recipient and next handler index on it.
    current: Option<Option<EntityNum>>,
    handler: usize,
    started_any: bool,
    /// A handler started on the current recipient, so finishing it
    /// is not charged as a handlerless visit.
    started_on_current: bool,
}

/// The budgets one top-level operation (one `emit_event`, or one
/// `tick` including every dispatch it causes) runs under. Aggregating
/// per operation is what bounds hostile graphs: every handler start
/// and every step in the whole tree is charged here.
struct Budget {
    dispatch_left: u32,
    emit_steps_left: u32,
    tick_steps_left: Option<u32>,
    report: DispatchReport,
    finished: u32,
    aborted: u32,
    budget_exhausted: bool,
}

impl Budget {
    /// Charges one dispatch visit that started nothing (a recipient
    /// with no handler for the event, a handler checked and passed
    /// over, a handler turned away at a cap) against the same step
    /// budgets cursor steps charge, without counting as a step run.
    /// A started handler is already charged to the dispatch budget,
    /// so step budgets keep their meaning for work that runs, while
    /// a fan-out over members with no handler costs the budget it
    /// walks, not just the handlers it starts. False when a budget
    /// is spent; the caller abandons the fan-out remainder and
    /// reports `step_capped`.
    fn charge_visit(&mut self) -> bool {
        if self.emit_steps_left == 0 || self.tick_steps_left == Some(0) {
            return false;
        }
        self.emit_steps_left -= 1;
        if let Some(left) = &mut self.tick_steps_left {
            *left -= 1;
        }
        true
    }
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
    /// Row starts in `entity_values` freed by `detach_entity`,
    /// reused by the next `bind_entity` so slot churn cannot grow
    /// the table past its peak bound-entity count.
    entity_free_rows: Vec<u32>,
    cursors: Vec<Cursor>,
    timers: TimerQueue<u32>,
    commands: ScriptCommands,
    next_order: u32,
    /// Event names by id, kept so `bind_entity` can resolve handler
    /// names after load.
    event_names: Vec<alloc::boxed::Box<[u8]>>,
    /// Explicit dispatch stack, reserved at load.
    work: Vec<Work>,
    /// Tick ready-set scratch, reserved at load.
    ready_scratch: Vec<usize>,
    tick_seq: u64,
}

// ---- Slice 8a load compilation -------------------------------------
//
// Diagnostics carry a sort key `(category, source index, sub-index)`
// so the report is in source order (version, registers, sequences,
// entity bindings, named bindings, derived warnings) even though
// compilation runs in dependency order (registers and groups before
// sequences). Group ids are first-mention order over entity bindings
// (`targetname`s then `target`, per entity in source order), then
// sequence group references in step order.

struct PendingDiag {
    order: (u8, usize, usize),
    diag: crate::load::LoadDiagnostic,
}

fn pending(
    order: (u8, usize, usize),
    severity: Severity,
    origin: Origin,
    kind: DiagnosticKind,
) -> PendingDiag {
    PendingDiag {
        order,
        diag: crate::load::LoadDiagnostic {
            severity,
            origin,
            kind,
        },
    }
}

fn intern(pool: &mut StringPool, bytes: &[u8], limit: u32) -> Option<StrId> {
    let start = pool.bytes.len();
    if start.checked_add(bytes.len())? > limit as usize
        || start > u32::MAX as usize
        || bytes.len() > u32::MAX as usize
    {
        return None;
    }
    pool.bytes.extend_from_slice(bytes);
    Some(StrId {
        start: start as u32,
        len: bytes.len() as u32,
    })
}

struct GroupInfo {
    name: StrId,
    members: Vec<EntityNum>,
    /// Origin of the first mention that survives load, for the
    /// empty-group warning.
    kept_mention: Option<Origin>,
}

struct Groups {
    infos: Vec<GroupInfo>,
    /// Lowercased name to id, so a mention is a lookup, not a scan
    /// of every group named so far.
    by_name: BTreeMap<Vec<u8>, GroupId>,
}

impl Groups {
    fn find(&self, name: &str) -> Option<GroupId> {
        self.by_name
            .get(name.to_ascii_lowercase().as_bytes())
            .copied()
    }

    /// The group for `name` (ASCII case-insensitive, stock `G_Find`
    /// `Q_stricmp`), created on first mention.
    fn mention(
        &mut self,
        pool: &mut StringPool,
        limits: RuntimeLimits,
        name: &str,
        origin: Origin,
        kept: bool,
    ) -> Result<GroupId, DiagnosticKind> {
        if let Some(id) = self.find(name) {
            if kept && self.infos[id.0 as usize].kept_mention.is_none() {
                self.infos[id.0 as usize].kept_mention = Some(origin);
            }
            return Ok(id);
        }
        if self.infos.len() >= limits.max_groups as usize {
            return Err(DiagnosticKind::LimitExceeded("max_groups"));
        }
        let Some(name_id) = intern(pool, name.as_bytes(), limits.max_string_bytes) else {
            return Err(DiagnosticKind::LimitExceeded("max_string_bytes"));
        };
        let id = GroupId(self.infos.len() as u32);
        self.infos.push(GroupInfo {
            name: name_id,
            members: Vec::new(),
            kept_mention: kept.then_some(origin),
        });
        self.by_name
            .insert(name.to_ascii_lowercase().into_bytes(), id);
        Ok(id)
    }
}

struct MergedBinding<'a> {
    entity: EntityNum,
    target: Option<GroupId>,
    scriptname: Option<Cow<'a, str>>,
    handlers: Vec<crate::authored::AuthoredHandler<'a>>,
}

struct KeptRegister {
    name: StrId,
    id: RegId,
    scope: Scope,
}

fn register_op_ok(kind: RegisterKind, op: RegOp) -> bool {
    match (kind, op) {
        (RegisterKind::Int { min, max }, RegOp::Set(v)) => (min..=max).contains(&v),
        (RegisterKind::Int { .. }, RegOp::Add(_)) => true,
        (RegisterKind::Bits, RegOp::Set(_)) => true,
        (RegisterKind::Bits, RegOp::SetBit(b) | RegOp::ClearBit(b)) => b < 32,
        _ => false,
    }
}

fn pred_ok(kind: RegisterKind, pred: Pred) -> bool {
    match (kind, pred) {
        (
            RegisterKind::Int { min, max },
            Pred::Eq(v) | Pred::Ne(v) | Pred::Lt(v) | Pred::Le(v) | Pred::Gt(v) | Pred::Ge(v),
        ) => (min..=max).contains(&v),
        (RegisterKind::Bits, Pred::Eq(_) | Pred::Ne(_)) => true,
        (RegisterKind::Bits, Pred::BitSet(b) | Pred::BitClear(b)) => b < 32,
        _ => false,
    }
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
        let mut diags: Vec<PendingDiag> = Vec::new();
        let mut report = LoadReport::default();
        let mut pool = StringPool::default();

        // Version gate. Lenient still loads what it can: the unknown
        // actions a newer minor added drop as unknown units below.
        if let Some(map) = script.requires
            && !registry.version().accepts(map)
        {
            diags.push(pending(
                (0, 0, 0),
                Severity::Error,
                script.requires_origin,
                DiagnosticKind::VersionRejected {
                    map,
                    game: registry.version(),
                },
            ));
        }

        // Registers, in declaration order per scope.
        let mut kept_registers: Vec<KeptRegister> = Vec::new();
        let mut global_regs: Vec<RegisterInfo> = Vec::new();
        let mut entity_regs_info: Vec<RegisterInfo> = Vec::new();
        let mut seen_register_names: BTreeSet<&str> = BTreeSet::new();
        for (index, decl) in script.registers.iter().enumerate() {
            let order = (1, index, 0);
            if seen_register_names.contains(decl.name.as_ref()) {
                diags.push(pending(
                    order,
                    Severity::Error,
                    decl.origin,
                    DiagnosticKind::DuplicateRegister,
                ));
                report.dropped_registers += 1;
                continue;
            }
            seen_register_names.insert(decl.name.as_ref());
            let valid = match decl.kind {
                RegisterKind::Int { min, max } => min <= max && (min..=max).contains(&decl.initial),
                RegisterKind::Bits => true,
            };
            if !valid {
                diags.push(pending(
                    order,
                    Severity::Error,
                    decl.origin,
                    DiagnosticKind::BadRegisterOp,
                ));
                report.dropped_registers += 1;
                continue;
            }
            let scope_len = match decl.scope {
                Scope::Global => global_regs.len(),
                Scope::Subject => entity_regs_info.len(),
            };
            if kept_registers.len() >= limits.max_registers as usize
                || scope_len > u16::MAX as usize
            {
                diags.push(pending(
                    order,
                    Severity::Error,
                    decl.origin,
                    DiagnosticKind::LimitExceeded("max_registers"),
                ));
                report.dropped_registers += 1;
                continue;
            }
            let Some(name) = intern(&mut pool, decl.name.as_bytes(), limits.max_string_bytes)
            else {
                diags.push(pending(
                    order,
                    Severity::Error,
                    decl.origin,
                    DiagnosticKind::LimitExceeded("max_string_bytes"),
                ));
                report.dropped_registers += 1;
                continue;
            };
            let id = RegId {
                entity_scope: decl.scope == Scope::Subject,
                index: scope_len as u16,
            };
            let info = RegisterInfo {
                name,
                kind: decl.kind,
                initial: decl.initial,
            };
            match decl.scope {
                Scope::Global => global_regs.push(info),
                Scope::Subject => entity_regs_info.push(info),
            }
            kept_registers.push(KeptRegister {
                name,
                id,
                scope: decl.scope,
            });
        }
        // Name and id indexes, built once: resolving a register
        // step is a lookup, not a scan of every declaration.
        let register_by_name: BTreeMap<Vec<u8>, usize> = kept_registers
            .iter()
            .enumerate()
            .map(|(i, r)| (pool.get(r.name).to_vec(), i))
            .collect();
        let resolve_register = |scope: Scope, name: &str| -> Result<RegId, DiagnosticKind> {
            match register_by_name
                .get(name.as_bytes())
                .map(|&i| &kept_registers[i])
            {
                Some(r) if r.scope == scope => Ok(r.id),
                Some(_) => Err(DiagnosticKind::BadRegisterOp),
                None => Err(DiagnosticKind::UnknownRegister),
            }
        };
        let register_kind = |id: RegId| -> RegisterKind {
            let infos = if id.entity_scope {
                &entity_regs_info
            } else {
                &global_regs
            };
            infos
                .get(id.index as usize)
                .map(|info| info.kind)
                .unwrap_or(RegisterKind::Bits)
        };

        // Merge entity bindings (one entity may be bound in pieces)
        // and collect groups and membership.
        let mut merged: Vec<MergedBinding<'_>> = Vec::new();
        let mut merged_at: BTreeMap<EntityNum, usize> = BTreeMap::new();
        let mut groups = Groups {
            infos: Vec::new(),
            by_name: BTreeMap::new(),
        };
        for (index, binding) in script.bindings.iter().enumerate() {
            let at = match merged_at.get(&binding.entity) {
                Some(&at) => at,
                None => {
                    merged.push(MergedBinding {
                        entity: binding.entity,
                        target: None,
                        scriptname: None,
                        handlers: Vec::new(),
                    });
                    merged_at.insert(binding.entity, merged.len() - 1);
                    merged.len() - 1
                }
            };
            for targetname in &binding.targetnames {
                match groups.mention(&mut pool, limits, targetname, binding.origin, true) {
                    Ok(id) => {
                        // Duplicates dedupe after the sort below;
                        // checking membership per mention would be
                        // quadratic in group size.
                        groups.infos[id.0 as usize].members.push(binding.entity);
                    }
                    Err(kind) => diags.push(pending(
                        (3, index, 0),
                        Severity::Error,
                        binding.origin,
                        kind,
                    )),
                }
            }
            if let Some(target) = &binding.target {
                match groups.mention(&mut pool, limits, target, binding.origin, true) {
                    Ok(id) => merged[at].target = Some(id),
                    Err(kind) => diags.push(pending(
                        (3, index, 1),
                        Severity::Error,
                        binding.origin,
                        kind,
                    )),
                }
            }
            if merged[at].scriptname.is_none() {
                merged[at].scriptname = binding.scriptname.clone();
            }
            merged[at].handlers.extend(binding.handlers.iter().cloned());
        }
        for group in &mut groups.infos {
            group.members.sort_unstable();
            group.members.dedup();
        }

        // Sequences.
        let mut sequences: Vec<CompiledSequence> = Vec::new();
        let mut steps: Vec<StepOp> = Vec::new();
        let mut params: Vec<ParamValue> = Vec::new();
        let mut kept_sequence_names: Vec<&str> = Vec::new();
        let mut all_sequence_names: BTreeSet<&str> = BTreeSet::new();
        for (index, sequence) in script.sequences.iter().enumerate() {
            if all_sequence_names.contains(sequence.name.as_ref()) {
                diags.push(pending(
                    (2, index, 0),
                    Severity::Error,
                    sequence.origin,
                    DiagnosticKind::DuplicateSequence,
                ));
                report.dropped_sequences += 1;
                continue;
            }
            all_sequence_names.insert(sequence.name.as_ref());
            if sequences.len() >= limits.max_sequences as usize
                || sequences.len() > u16::MAX as usize
            {
                diags.push(pending(
                    (2, index, 0),
                    Severity::Error,
                    sequence.origin,
                    DiagnosticKind::LimitExceeded("max_sequences"),
                ));
                report.dropped_sequences += 1;
                continue;
            }
            // Labels first: name -> compiled step index it lands on.
            let mut labels: BTreeMap<&str, usize> = BTreeMap::new();
            let mut compiled_index = 0usize;
            let mut sequence_ok = true;
            for (step_index, step) in sequence.steps.iter().enumerate() {
                match &step.op {
                    AuthoredOp::Label(name) => {
                        if labels.contains_key(name.as_ref()) {
                            diags.push(pending(
                                (2, index, step_index),
                                Severity::Error,
                                step.origin,
                                DiagnosticKind::DuplicateLabel,
                            ));
                            sequence_ok = false;
                        } else {
                            labels.insert(name.as_ref(), compiled_index);
                        }
                    }
                    _ => compiled_index += 1,
                }
            }
            let label_target = |name: &str,
                                at: usize,
                                origin: Origin,
                                diags: &mut Vec<PendingDiag>,
                                order: (u8, usize, usize)|
             -> Option<u16> {
                match labels.get(name) {
                    None => {
                        diags.push(pending(
                            order,
                            Severity::Error,
                            origin,
                            DiagnosticKind::UnknownLabel,
                        ));
                        None
                    }
                    Some(target) if *target <= at => {
                        diags.push(pending(
                            order,
                            Severity::Error,
                            origin,
                            DiagnosticKind::BackwardBranch,
                        ));
                        None
                    }
                    Some(target) => u16::try_from(*target).ok(),
                }
            };

            let mut temp_steps: Vec<StepOp> = Vec::new();
            let mut temp_params: Vec<ParamValue> = Vec::new();
            let mut temp_strings: Vec<u8> = Vec::new();
            let mut referenced_groups: Vec<GroupId> = Vec::new();
            let mut at = 0usize;
            for (step_index, step) in sequence.steps.iter().enumerate() {
                let order = (2, index, step_index);
                let mut fail = |diags: &mut Vec<PendingDiag>, kind: DiagnosticKind| {
                    diags.push(pending(order, Severity::Error, step.origin, kind));
                    sequence_ok = false;
                };
                match &step.op {
                    AuthoredOp::Label(_) => continue,
                    AuthoredOp::Call { action, args } => {
                        let Some((action_id, alias_since)) = registry.resolve(action.as_bytes())
                        else {
                            fail(&mut diags, DiagnosticKind::UnknownAction);
                            temp_steps.push(StepOp::Halt);
                            at += 1;
                            continue;
                        };
                        if let Some(since) = alias_since {
                            diags.push(pending(
                                order,
                                Severity::Warning,
                                step.origin,
                                DiagnosticKind::DeprecatedAlias { since },
                            ));
                        }
                        let spec = registry.spec(action_id).expect("resolved action");
                        for (name, _) in args {
                            if !spec.params.iter().any(|p| p.name == name.as_ref()) {
                                diags.push(pending(
                                    order,
                                    Severity::Warning,
                                    step.origin,
                                    DiagnosticKind::UnknownParam,
                                ));
                            }
                        }
                        let slice_start = temp_params.len();
                        for param in spec.params {
                            let supplied: Vec<&crate::authored::AuthoredArg<'_>> = args
                                .iter()
                                .filter(|(n, _)| n.as_ref() == param.name)
                                .map(|(_, v)| v)
                                .collect();
                            if supplied.len() > 1 {
                                fail(&mut diags, DiagnosticKind::WrongKind(param.name));
                            }
                            let value = match supplied.first() {
                                None => match param.default {
                                    None => {
                                        fail(&mut diags, DiagnosticKind::MissingParam(param.name));
                                        None
                                    }
                                    Some(default) => Some(match default {
                                        ParamDefault::Int(v) => ParamValue::Int(v),
                                        ParamDefault::Float(v) => ParamValue::Float(v),
                                        ParamDefault::Bool(v) => ParamValue::Bool(v),
                                        ParamDefault::Enum(v) => ParamValue::Enum(v),
                                        ParamDefault::Str(v) => {
                                            let start = temp_strings.len() as u32;
                                            temp_strings.extend_from_slice(v.as_bytes());
                                            ParamValue::Str(StrId {
                                                start,
                                                len: v.len() as u32,
                                            })
                                        }
                                        ParamDefault::Vec3(v) => ParamValue::Vec3(v),
                                        ParamDefault::NoEntity => ParamValue::Entity(None),
                                    }),
                                },
                                Some(arg) => {
                                    use crate::authored::AuthoredArg as Arg;
                                    match (param.kind, arg) {
                                        (ParamKind::Int { min, max }, Arg::Int(v)) => {
                                            if (min..=max).contains(v) {
                                                Some(ParamValue::Int(*v))
                                            } else {
                                                fail(
                                                    &mut diags,
                                                    DiagnosticKind::OutOfRange(param.name),
                                                );
                                                None
                                            }
                                        }
                                        (ParamKind::Float { min, max }, Arg::Int(v)) => {
                                            let v = *v as f32;
                                            if (min..=max).contains(&v) {
                                                Some(ParamValue::Float(v))
                                            } else {
                                                fail(
                                                    &mut diags,
                                                    DiagnosticKind::OutOfRange(param.name),
                                                );
                                                None
                                            }
                                        }
                                        (ParamKind::Float { min, max }, Arg::Float(v)) => {
                                            if v.is_finite() && (min..=max).contains(v) {
                                                Some(ParamValue::Float(*v))
                                            } else {
                                                fail(
                                                    &mut diags,
                                                    DiagnosticKind::OutOfRange(param.name),
                                                );
                                                None
                                            }
                                        }
                                        (ParamKind::Bool, Arg::Bool(v)) => {
                                            Some(ParamValue::Bool(*v))
                                        }
                                        (ParamKind::Enum(names), Arg::Text(v)) => {
                                            match names.iter().position(|n| *n == v.as_ref()) {
                                                Some(i) => Some(ParamValue::Enum(i as u16)),
                                                None => {
                                                    fail(
                                                        &mut diags,
                                                        DiagnosticKind::OutOfRange(param.name),
                                                    );
                                                    None
                                                }
                                            }
                                        }
                                        (ParamKind::EntityRef, Arg::Text(v)) => {
                                            match groups.mention(
                                                &mut pool,
                                                limits,
                                                v,
                                                step.origin,
                                                false,
                                            ) {
                                                Ok(id) => {
                                                    referenced_groups.push(id);
                                                    Some(ParamValue::Entity(Some(id)))
                                                }
                                                Err(kind) => {
                                                    fail(&mut diags, kind);
                                                    None
                                                }
                                            }
                                        }
                                        (ParamKind::Str { max_len }, Arg::Text(v)) => {
                                            if v.len() <= max_len as usize {
                                                let start = temp_strings.len() as u32;
                                                temp_strings.extend_from_slice(v.as_bytes());
                                                Some(ParamValue::Str(StrId {
                                                    start,
                                                    len: v.len() as u32,
                                                }))
                                            } else {
                                                fail(
                                                    &mut diags,
                                                    DiagnosticKind::OutOfRange(param.name),
                                                );
                                                None
                                            }
                                        }
                                        (ParamKind::Vec3, Arg::Vec3(v)) => {
                                            if v.iter().all(|c| c.is_finite()) {
                                                Some(ParamValue::Vec3(*v))
                                            } else {
                                                fail(
                                                    &mut diags,
                                                    DiagnosticKind::OutOfRange(param.name),
                                                );
                                                None
                                            }
                                        }
                                        _ => {
                                            fail(&mut diags, DiagnosticKind::WrongKind(param.name));
                                            None
                                        }
                                    }
                                }
                            };
                            // A placeholder keeps indexes aligned while
                            // the sequence is being rejected; a dropped
                            // sequence's params never reach the pool.
                            temp_params.push(value.unwrap_or(ParamValue::Bool(false)));
                        }
                        temp_steps.push(StepOp::Call(
                            action_id,
                            ParamSlice {
                                start: slice_start as u32,
                                len: spec.params.len() as u16,
                            },
                        ));
                    }
                    AuthoredOp::WaitMs(ms) => {
                        if *ms < 0 {
                            fail(&mut diags, DiagnosticKind::NegativeWait);
                        }
                        temp_steps.push(StepOp::WaitMs(*ms));
                    }
                    AuthoredOp::WaitRange { min_ms, max_ms } => {
                        if *min_ms < 0 || max_ms < min_ms {
                            fail(&mut diags, DiagnosticKind::NegativeWait);
                        }
                        temp_steps.push(StepOp::WaitRange {
                            min_ms: *min_ms,
                            max_ms: *max_ms,
                        });
                    }
                    AuthoredOp::WaitStock { wait_s, random_s } => {
                        if !wait_s.is_finite() || !random_s.is_finite() {
                            fail(&mut diags, DiagnosticKind::OutOfRange("wait_stock"));
                        }
                        temp_steps.push(StepOp::WaitStock {
                            wait_s: *wait_s,
                            random_s: *random_s,
                        });
                    }
                    AuthoredOp::Emit {
                        to,
                        event,
                        pick_one,
                    } => {
                        let event_id = match registry.event(event.as_bytes()) {
                            Some(id) => id,
                            None => {
                                fail(&mut diags, DiagnosticKind::UnknownEvent);
                                EventId(0)
                            }
                        };
                        let target = match to {
                            AuthoredTarget::Subject => Target::Subject,
                            AuthoredTarget::Activator => Target::Activator,
                            AuthoredTarget::Targets => Target::Targets,
                            AuthoredTarget::Global => Target::Global,
                            AuthoredTarget::Group(name) => {
                                match groups.mention(&mut pool, limits, name, step.origin, false) {
                                    Ok(id) => {
                                        referenced_groups.push(id);
                                        Target::Group(id)
                                    }
                                    Err(kind) => {
                                        fail(&mut diags, kind);
                                        Target::Global
                                    }
                                }
                            }
                        };
                        temp_steps.push(StepOp::Emit {
                            target,
                            event: event_id,
                            pick_one: *pick_one,
                        });
                    }
                    AuthoredOp::Reg { scope, reg, op } => {
                        let reg_id = match resolve_register(*scope, reg) {
                            Ok(id) => {
                                if !register_op_ok(register_kind(id), *op) {
                                    fail(&mut diags, DiagnosticKind::BadRegisterOp);
                                }
                                id
                            }
                            Err(kind) => {
                                fail(&mut diags, kind);
                                RegId {
                                    entity_scope: false,
                                    index: 0,
                                }
                            }
                        };
                        temp_steps.push(StepOp::Reg {
                            reg: reg_id,
                            op: *op,
                        });
                    }
                    AuthoredOp::Guard {
                        scope,
                        reg,
                        pred,
                        on_fail,
                    } => {
                        let reg_id = match resolve_register(*scope, reg) {
                            Ok(id) => {
                                if !pred_ok(register_kind(id), *pred) {
                                    fail(&mut diags, DiagnosticKind::BadRegisterOp);
                                }
                                id
                            }
                            Err(kind) => {
                                fail(&mut diags, kind);
                                RegId {
                                    entity_scope: false,
                                    index: 0,
                                }
                            }
                        };
                        let target = match on_fail {
                            crate::authored::OnFail::Abort => None,
                            crate::authored::OnFail::SkipTo(name) => {
                                match label_target(name, at, step.origin, &mut diags, order) {
                                    Some(t) => Some(t),
                                    None => {
                                        sequence_ok = false;
                                        None
                                    }
                                }
                            }
                        };
                        temp_steps.push(StepOp::Guard {
                            reg: reg_id,
                            pred: *pred,
                            on_fail: target,
                        });
                    }
                    AuthoredOp::BranchIf {
                        scope,
                        reg,
                        pred,
                        to,
                    } => {
                        let reg_id = match resolve_register(*scope, reg) {
                            Ok(id) => {
                                if !pred_ok(register_kind(id), *pred) {
                                    fail(&mut diags, DiagnosticKind::BadRegisterOp);
                                }
                                id
                            }
                            Err(kind) => {
                                fail(&mut diags, kind);
                                RegId {
                                    entity_scope: false,
                                    index: 0,
                                }
                            }
                        };
                        let target = match label_target(to, at, step.origin, &mut diags, order) {
                            Some(t) => t,
                            None => {
                                sequence_ok = false;
                                0
                            }
                        };
                        temp_steps.push(StepOp::BranchIf {
                            reg: reg_id,
                            pred: *pred,
                            to: target,
                        });
                    }
                    AuthoredOp::WaitWhile { scope, reg, pred } => {
                        let reg_id = match resolve_register(*scope, reg) {
                            Ok(id) => {
                                if !pred_ok(register_kind(id), *pred) {
                                    fail(&mut diags, DiagnosticKind::BadRegisterOp);
                                }
                                id
                            }
                            Err(kind) => {
                                fail(&mut diags, kind);
                                RegId {
                                    entity_scope: false,
                                    index: 0,
                                }
                            }
                        };
                        temp_steps.push(StepOp::WaitWhile {
                            reg: reg_id,
                            pred: *pred,
                        });
                    }
                    AuthoredOp::Halt => temp_steps.push(StepOp::Halt),
                }
                at += 1;
            }
            if temp_steps.len() > u16::MAX as usize
                || steps.len() + temp_steps.len() > limits.max_steps as usize
            {
                diags.push(pending(
                    (2, index, 0),
                    Severity::Error,
                    sequence.origin,
                    DiagnosticKind::LimitExceeded("max_steps"),
                ));
                sequence_ok = false;
            }
            if !sequence_ok {
                report.dropped_sequences += 1;
                continue;
            }
            // Keep: intern the name and the label strings, adjusting
            // the temporary spans into the map pool.
            let needed = sequence.name.len() + temp_strings.len();
            if pool.bytes.len() + needed > limits.max_string_bytes as usize {
                diags.push(pending(
                    (2, index, 0),
                    Severity::Error,
                    sequence.origin,
                    DiagnosticKind::LimitExceeded("max_string_bytes"),
                ));
                report.dropped_sequences += 1;
                continue;
            }
            let name = intern(&mut pool, sequence.name.as_bytes(), limits.max_string_bytes)
                .expect("string budget checked above");
            let string_base = pool.bytes.len() as u32;
            pool.bytes.extend_from_slice(&temp_strings);
            for value in &mut temp_params {
                if let ParamValue::Str(id) = value {
                    id.start += string_base;
                }
            }
            let param_base = params.len() as u32;
            for step in &mut temp_steps {
                if let StepOp::Call(_, slice) = step {
                    slice.start += param_base;
                }
            }
            for id in referenced_groups {
                if groups.infos[id.0 as usize].kept_mention.is_none() {
                    groups.infos[id.0 as usize].kept_mention = Some(sequence.origin);
                }
            }
            kept_sequence_names.push(sequence.name.as_ref());
            sequences.push(CompiledSequence {
                name,
                first_step: steps.len() as u32,
                len: temp_steps.len() as u16,
                on_busy: sequence.on_busy,
            });
            steps.extend(temp_steps);
            params.extend(temp_params);
        }
        let sequence_by_name: BTreeMap<&str, SequenceId> = kept_sequence_names
            .iter()
            .enumerate()
            .map(|(i, n)| (*n, SequenceId(i as u16)))
            .collect();
        let sequence_id =
            |name: &str| -> Option<SequenceId> { sequence_by_name.get(name).copied() };

        // Handlers: entity bindings first (lump order), then named
        // companion bindings in document order.
        let mut bound_handlers: Vec<Vec<(EventId, SequenceId)>> =
            merged.iter().map(|_| Vec::new()).collect();
        let mut global_handlers: Vec<(EventId, SequenceId)> = Vec::new();
        let mut handler_count: u32 = 0;
        let mut resolve_handler = |handler: &crate::authored::AuthoredHandler<'_>,
                                   order: (u8, usize, usize),
                                   diags: &mut Vec<PendingDiag>,
                                   report: &mut LoadReport|
         -> Option<(EventId, SequenceId)> {
            let event = registry.event(handler.event.as_bytes());
            if event.is_none() {
                diags.push(pending(
                    order,
                    Severity::Error,
                    handler.origin,
                    DiagnosticKind::UnknownEvent,
                ));
            }
            let sequence = sequence_id(&handler.sequence);
            if sequence.is_none() && !all_sequence_names.contains(handler.sequence.as_ref()) {
                diags.push(pending(
                    order,
                    Severity::Error,
                    handler.origin,
                    DiagnosticKind::UnknownSequence,
                ));
            }
            match (event, sequence) {
                (Some(event), Some(sequence)) => {
                    if handler_count >= limits.max_bindings {
                        diags.push(pending(
                            order,
                            Severity::Error,
                            handler.origin,
                            DiagnosticKind::LimitExceeded("max_bindings"),
                        ));
                        report.dropped_handlers += 1;
                        None
                    } else {
                        handler_count += 1;
                        Some((event, sequence))
                    }
                }
                _ => {
                    report.dropped_handlers += 1;
                    None
                }
            }
        };
        for (index, binding) in merged.iter().enumerate() {
            for (sub, handler) in binding.handlers.iter().enumerate() {
                if let Some(resolved) =
                    resolve_handler(handler, (3, index, sub), &mut diags, &mut report)
                {
                    bound_handlers[index].push(resolved);
                }
            }
        }
        // First entity per scriptname (case-insensitive), indexed
        // once instead of scanned per named binding.
        let mut by_scriptname: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
        for (at, binding) in merged.iter().enumerate() {
            if let Some(scriptname) = &binding.scriptname {
                by_scriptname
                    .entry(scriptname.to_ascii_lowercase().into_bytes())
                    .or_insert(at);
            }
        }
        for (index, (name, handlers)) in script.named_bindings.iter().enumerate() {
            let recipients: Option<Vec<usize>> = match name {
                None => None,
                Some(name) => {
                    if let Some(&at) = by_scriptname.get(name.to_ascii_lowercase().as_bytes()) {
                        Some(vec![at])
                    } else if let Some(group) = groups.find(name) {
                        let members = &groups.infos[group.0 as usize].members;
                        if members.is_empty() {
                            Some(Vec::new())
                        } else {
                            Some(
                                members
                                    .iter()
                                    .filter_map(|entity| merged_at.get(entity).copied())
                                    .collect(),
                            )
                        }
                    } else {
                        Some(Vec::new())
                    }
                }
            };
            match recipients {
                None => {
                    for (sub, handler) in handlers.iter().enumerate() {
                        if let Some(resolved) =
                            resolve_handler(handler, (4, index, sub), &mut diags, &mut report)
                        {
                            // A global handler has no subject, so
                            // entity-scope register steps in its
                            // sequence can never do anything; say so
                            // instead of letting it load silently.
                            let compiled = &sequences[resolved.1.0 as usize];
                            let range = compiled.first_step as usize
                                ..compiled.first_step as usize + compiled.len as usize;
                            let subjectless = steps[range].iter().any(|step| match step {
                                StepOp::Reg { reg, .. }
                                | StepOp::Guard { reg, .. }
                                | StepOp::BranchIf { reg, .. }
                                | StepOp::WaitWhile { reg, .. } => reg.entity_scope,
                                _ => false,
                            });
                            if subjectless {
                                diags.push(pending(
                                    (4, index, sub),
                                    Severity::Warning,
                                    handler.origin,
                                    DiagnosticKind::EntityRegisterWithoutSubject,
                                ));
                            }
                            global_handlers.push(resolved);
                        }
                    }
                }
                Some(recipients) if recipients.is_empty() => {
                    for (sub, handler) in handlers.iter().enumerate() {
                        diags.push(pending(
                            (4, index, sub),
                            Severity::Error,
                            handler.origin,
                            DiagnosticKind::UnknownEntityName,
                        ));
                        report.dropped_handlers += 1;
                    }
                }
                Some(recipients) => {
                    for recipient in recipients {
                        for (sub, handler) in handlers.iter().enumerate() {
                            if let Some(resolved) =
                                resolve_handler(handler, (4, index, sub), &mut diags, &mut report)
                            {
                                bound_handlers[recipient].push(resolved);
                            }
                        }
                    }
                }
            }
        }

        // Empty groups that surviving data still references.
        for (index, group) in groups.infos.iter().enumerate() {
            if group.members.is_empty()
                && let Some(origin) = group.kept_mention
            {
                diags.push(pending(
                    (5, index, 0),
                    Severity::Warning,
                    origin,
                    DiagnosticKind::EmptyGroup,
                ));
            }
        }

        // Zero-delay cycles: sequence graph over emits that can fire
        // before any wait, in handler context. Static approximation:
        // guards and branches are not evaluated, a `Pending` action
        // does not break the chain, activator emits are skipped.
        //
        // The graph is built from indexes, not context scans: each
        // sequence's pre-wait emits are classified once, group and
        // global recipients are memoized per (group, event), and
        // subject/targets recipients resolve through the entity
        // index, so load cost stays near the authored size instead
        // of multiplying contexts by emits by members.
        {
            // Recipients of one event on one entity, as sequence ids.
            let subject_recipients = |entity: EntityNum, event: EventId| -> Vec<usize> {
                merged_at
                    .get(&entity)
                    .map(|&at| {
                        bound_handlers[at]
                            .iter()
                            .filter(|(e, _)| *e == event)
                            .map(|(_, s)| s.0 as usize)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            // Memoized recipients per (group, event) and per global
            // event, deduplicated: an edge exists or it does not.
            let mut group_recipients: BTreeMap<(u32, u16), Vec<usize>> = BTreeMap::new();
            let mut global_recipients: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
            // Contexts grouped by sequence: the subjects it is bound
            // on (None for a global handler), deduplicated per
            // sequence below.
            let mut contexts: Vec<Vec<Option<EntityNum>>> =
                sequences.iter().map(|_| Vec::new()).collect();
            for (at, binding) in merged.iter().enumerate() {
                for (_, sequence) in &bound_handlers[at] {
                    contexts[sequence.0 as usize].push(Some(binding.entity));
                }
            }
            for (_, sequence) in &global_handlers {
                contexts[sequence.0 as usize].push(None);
            }
            let mut edges: Vec<Vec<usize>> = sequences.iter().map(|_| Vec::new()).collect();
            // Edge dedup by stamp, so adding an edge is O(1) however
            // many recipients a fan-out names.
            let mut seen_stamp = vec![0u32; sequences.len()];
            for (seq_index, subjects) in contexts.iter_mut().enumerate() {
                if subjects.is_empty() {
                    continue;
                }
                subjects.sort_unstable();
                subjects.dedup();
                let compiled = &sequences[seq_index];
                let range = compiled.first_step as usize
                    ..compiled.first_step as usize + compiled.len as usize;
                // Classify this sequence's pre-wait emits once.
                let mut group_emits: Vec<(GroupId, EventId)> = Vec::new();
                let mut global_emits: Vec<EventId> = Vec::new();
                let mut subject_emits: Vec<EventId> = Vec::new();
                let mut targets_emits: Vec<EventId> = Vec::new();
                for step in &steps[range] {
                    match step {
                        StepOp::WaitMs(_)
                        | StepOp::WaitRange { .. }
                        | StepOp::WaitStock { .. }
                        | StepOp::WaitWhile { .. } => break,
                        StepOp::Emit { target, event, .. } => match target {
                            Target::Subject => subject_emits.push(*event),
                            Target::Activator => {}
                            Target::Targets => targets_emits.push(*event),
                            Target::Group(group) => group_emits.push((*group, *event)),
                            Target::Global => global_emits.push(*event),
                        },
                        _ => {}
                    }
                }
                let stamp = seq_index as u32 + 1;
                let add_edges = |recipients: &[usize],
                                 edges: &mut Vec<Vec<usize>>,
                                 seen_stamp: &mut Vec<u32>| {
                    for &recipient in recipients {
                        if seen_stamp[recipient] != stamp {
                            seen_stamp[recipient] = stamp;
                            edges[seq_index].push(recipient);
                        }
                    }
                };
                // Group and global edges do not depend on the
                // subject: once per sequence, not once per context.
                for (group, event) in group_emits {
                    let recipients =
                        group_recipients
                            .entry((group.0, event.0))
                            .or_insert_with(|| {
                                let mut found: Vec<usize> = groups.infos[group.0 as usize]
                                    .members
                                    .iter()
                                    .flat_map(|entity| subject_recipients(*entity, event))
                                    .collect();
                                found.sort_unstable();
                                found.dedup();
                                found
                            });
                    add_edges(recipients, &mut edges, &mut seen_stamp);
                }
                for event in global_emits {
                    let recipients = global_recipients.entry(event.0).or_insert_with(|| {
                        let mut found: Vec<usize> = global_handlers
                            .iter()
                            .filter(|(e, _)| *e == event)
                            .map(|(_, s)| s.0 as usize)
                            .collect();
                        found.sort_unstable();
                        found.dedup();
                        found
                    });
                    add_edges(recipients, &mut edges, &mut seen_stamp);
                }
                // Subject emits: one lookup per distinct subject.
                if !subject_emits.is_empty() {
                    subject_emits.sort_unstable();
                    subject_emits.dedup();
                    for subject in subjects.iter().flatten() {
                        for event in &subject_emits {
                            let recipients = subject_recipients(*subject, *event);
                            add_edges(&recipients, &mut edges, &mut seen_stamp);
                        }
                    }
                }
                // Targets emits: one memoized group lookup per
                // distinct target group among the subjects.
                if !targets_emits.is_empty() {
                    targets_emits.sort_unstable();
                    targets_emits.dedup();
                    let mut target_groups: Vec<GroupId> = subjects
                        .iter()
                        .flatten()
                        .filter_map(|entity| {
                            merged_at.get(entity).and_then(|&at| merged[at].target)
                        })
                        .collect();
                    target_groups.sort_unstable();
                    target_groups.dedup();
                    for group in target_groups {
                        for event in &targets_emits {
                            let recipients = group_recipients
                                .entry((group.0, event.0))
                                .or_insert_with(|| {
                                    let mut found: Vec<usize> = groups.infos[group.0 as usize]
                                        .members
                                        .iter()
                                        .flat_map(|entity| subject_recipients(*entity, *event))
                                        .collect();
                                    found.sort_unstable();
                                    found.dedup();
                                    found
                                });
                            add_edges(recipients, &mut edges, &mut seen_stamp);
                        }
                    }
                }
            }
            // Kosaraju, iterative.
            let n = edges.len();
            let mut visited = vec![false; n];
            let mut finish_order: Vec<usize> = Vec::new();
            for start in 0..n {
                if visited[start] {
                    continue;
                }
                let mut stack = vec![(start, 0usize)];
                visited[start] = true;
                while let Some((node, child)) = stack.last_mut() {
                    if *child < edges[*node].len() {
                        let next = edges[*node][*child];
                        *child += 1;
                        if !visited[next] {
                            visited[next] = true;
                            stack.push((next, 0));
                        }
                    } else {
                        finish_order.push(*node);
                        stack.pop();
                    }
                }
            }
            let mut reverse: Vec<Vec<usize>> = sequences.iter().map(|_| Vec::new()).collect();
            for (from, tos) in edges.iter().enumerate() {
                for to in tos {
                    reverse[*to].push(from);
                }
            }
            let mut assigned = vec![false; n];
            for start in finish_order.into_iter().rev() {
                if assigned[start] {
                    continue;
                }
                let mut component = Vec::new();
                let mut stack = vec![start];
                assigned[start] = true;
                while let Some(node) = stack.pop() {
                    component.push(node);
                    for next in &reverse[node] {
                        if !assigned[*next] {
                            assigned[*next] = true;
                            stack.push(*next);
                        }
                    }
                }
                let cyclic = component.len() > 1 || edges[component[0]].contains(&component[0]);
                if cyclic {
                    let first = *component.iter().min().expect("non-empty component");
                    let origin = script
                        .sequences
                        .iter()
                        .find(|s| s.name.as_ref() == kept_sequence_names[first])
                        .map(|s| s.origin)
                        .unwrap_or(Origin::Game);
                    let mut members = component.clone();
                    members.sort_unstable();
                    let names = members
                        .iter()
                        .map(|&i| alloc::string::String::from(kept_sequence_names[i]))
                        .collect();
                    diags.push(pending(
                        (6, first, 0),
                        Severity::Warning,
                        origin,
                        DiagnosticKind::ZeroDelayCycle(names),
                    ));
                }
            }
        }

        diags.sort_by_key(|d| d.order);
        report.diagnostics = diags.into_iter().map(|d| d.diag).collect();
        if policy == LoadPolicy::Strict && report.errors().next().is_some() {
            return Err(LoadError::Rejected(report));
        }

        // Bound entities sorted by number, register rows in that order.
        let mut order: Vec<usize> = (0..merged.len()).collect();
        order.sort_by_key(|at| merged[*at].entity);
        let entity_reg_count = entity_regs_info.len();
        let mut bound = Vec::new();
        let mut entity_values = Vec::new();
        for (row, at) in order.into_iter().enumerate() {
            bound.push(Bound {
                entity: merged[at].entity,
                target: merged[at].target,
                handlers: bound_handlers[at].clone(),
                reg_row: (row * entity_reg_count) as u32,
            });
            entity_values.extend(entity_regs_info.iter().map(|r| r.initial));
        }
        let global_values = global_regs.iter().map(|r| r.initial).collect();
        let group_names = groups.infos.iter().map(|g| g.name).collect();
        let group_members = groups.infos.into_iter().map(|g| g.members).collect();
        let event_names = (0..registry.event_count())
            .map(|i| {
                registry
                    .event_name(EventId(i as u16))
                    .unwrap_or("")
                    .as_bytes()
                    .into()
            })
            .collect();
        // Reserve steady-state storage now so tick/emit allocate
        // nothing while work stays under the limits. A capacity that
        // cannot be reserved grows on demand instead of panicking.
        let mut cursors = Vec::new();
        let _ = cursors.try_reserve(limits.max_active as usize);
        let mut work = Vec::new();
        let _ = work.try_reserve(1024);
        let mut ready_scratch = Vec::new();
        let _ = ready_scratch.try_reserve(limits.max_active as usize);
        let mut commands = ScriptCommands::default();
        let _ = commands.queue.try_reserve(256);
        let scripting = MapScripting {
            limits,
            strings: pool,
            sequences,
            steps,
            params,
            group_names,
            groups: group_members,
            bound,
            global_handlers,
            global_regs,
            entity_regs_info,
            global_values,
            entity_values,
            entity_free_rows: Vec::new(),
            cursors,
            timers: TimerQueue::with_capacity(limits.max_active as usize),
            commands,
            next_order: 0,
            event_names,
            work,
            ready_scratch,
            tick_seq: 0,
        };
        Ok((scripting, report))
    }

    pub fn limits(&self) -> RuntimeLimits {
        self.limits
    }

    /// A group by `targetname`, ASCII case-insensitive (stock
    /// `G_Find` uses `Q_stricmp`).
    pub fn group(&self, name: &[u8]) -> Option<GroupId> {
        self.group_names
            .iter()
            .position(|id| self.strings.get(*id).eq_ignore_ascii_case(name))
            .map(|i| GroupId(i as u32))
    }

    /// Members in ascending entity number.
    pub fn members(&self, group: GroupId) -> &[EntityNum] {
        self.group_view().members(group)
    }

    pub fn sequence(&self, name: &[u8]) -> Option<SequenceId> {
        self.sequences
            .iter()
            .position(|s| self.strings.get(s.name) == name)
            .map(|i| SequenceId(i as u16))
    }

    /// A register by name; entity-scope registers shadow nothing, the
    /// names are unique across both scopes.
    pub fn register(&self, name: &[u8]) -> Option<RegId> {
        if let Some(i) = self
            .global_regs
            .iter()
            .position(|r| self.strings.get(r.name) == name)
        {
            return Some(RegId {
                entity_scope: false,
                index: i as u16,
            });
        }
        self.entity_regs_info
            .iter()
            .position(|r| self.strings.get(r.name) == name)
            .map(|i| RegId {
                entity_scope: true,
                index: i as u16,
            })
    }

    /// A register's value: `entity` is ignored for a global register
    /// and required for an entity one.
    pub fn read_register(&self, reg: RegId, entity: Option<EntityNum>) -> Option<i32> {
        if reg.entity_scope {
            if reg.index as usize >= self.entity_regs_info.len() {
                return None;
            }
            let bound = &self.bound[self.bound_at(entity?)?];
            self.entity_values
                .get(bound.reg_row as usize + reg.index as usize)
                .copied()
        } else {
            self.global_values.get(reg.index as usize).copied()
        }
    }

    /// Game-side write (a constructible finished): bounds checked,
    /// never saturated, so a game bug surfaces.
    pub fn write_register(
        &mut self,
        reg: RegId,
        entity: Option<EntityNum>,
        value: i32,
    ) -> Result<(), RegisterError> {
        let info = if reg.entity_scope {
            self.entity_regs_info.get(reg.index as usize)
        } else {
            self.global_regs.get(reg.index as usize)
        }
        .ok_or(RegisterError::UnknownRegister)?;
        if let RegisterKind::Int { min, max } = info.kind
            && !(min..=max).contains(&value)
        {
            return Err(RegisterError::OutOfRange);
        }
        if reg.entity_scope {
            let row = entity
                .and_then(|entity| self.bound_at(entity))
                .map(|at| self.bound[at].reg_row)
                .ok_or(RegisterError::UnboundEntity)?;
            if let Some(slot) = self
                .entity_values
                .get_mut(row as usize + reg.index as usize)
            {
                *slot = value;
            }
        } else if let Some(slot) = self.global_values.get_mut(reg.index as usize) {
            *slot = value;
        }
        Ok(())
    }

    /// Binds an entity spawned after load (by the game, mid-map) to
    /// existing groups and handlers. Names nothing at load mentioned
    /// are ignored (no one can target them). Rebinding an entity
    /// replaces its binding.
    pub fn bind_entity(&mut self, binding: &crate::authored::EntityBinding<'_>) -> LoadReport {
        let mut report = LoadReport::default();
        // Groups first: join every known group named, leave the rest.
        for members in &mut self.groups {
            members.retain(|e| *e != binding.entity);
        }
        for name in &binding.targetnames {
            if let Some(group) = self.group(name.as_bytes()) {
                let members = &mut self.groups[group.0 as usize];
                if !members.contains(&binding.entity) {
                    let at = members.partition_point(|e| *e < binding.entity);
                    members.insert(at, binding.entity);
                }
            }
        }
        let target = binding
            .target
            .as_deref()
            .and_then(|name| self.group(name.as_bytes()));
        let mut handlers = Vec::new();
        for handler in &binding.handlers {
            let event = self
                .event_names
                .iter()
                .position(|n| &**n == handler.event.as_bytes())
                .map(|i| EventId(i as u16));
            let sequence = self.sequence(handler.sequence.as_bytes());
            match (event, sequence) {
                (Some(event), Some(sequence)) => handlers.push((event, sequence)),
                _ => report.dropped_handlers += 1,
            }
        }
        match self.bound_at(binding.entity) {
            Some(at) => {
                self.bound[at].target = target;
                self.bound[at].handlers = handlers;
            }
            None => {
                // Reuse a detached entity's row before growing the
                // table, so spawn/free churn stays at its peak size.
                let reg_row = match self.entity_free_rows.pop() {
                    Some(row) => {
                        for (i, info) in self.entity_regs_info.iter().enumerate() {
                            if let Some(slot) = self.entity_values.get_mut(row as usize + i) {
                                *slot = info.initial;
                            }
                        }
                        row
                    }
                    None => {
                        let row = self.entity_values.len() as u32;
                        self.entity_values
                            .extend(self.entity_regs_info.iter().map(|r| r.initial));
                        row
                    }
                };
                let at = self.bound.partition_point(|b| b.entity < binding.entity);
                self.bound.insert(
                    at,
                    Bound {
                        entity: binding.entity,
                        target,
                        handlers,
                        reg_row,
                    },
                );
            }
        }
        report
    }

    /// Forgets an entity: cancels its cursors and waits, clears it as
    /// an activator, removes it from groups, drops its register row.
    /// Safe mid-dispatch from a callback through
    /// [`ScriptCommands::detach`]; a direct call between ticks is safe
    /// too. Unknown entities are a no-op.
    pub fn detach_entity(&mut self, entity: EntityNum) {
        if let Some(at) = self.bound_at(entity) {
            let bound = self.bound.remove(at);
            if !self.entity_regs_info.is_empty() {
                self.entity_free_rows.push(bound.reg_row);
            }
        }
        for members in &mut self.groups {
            members.retain(|e| *e != entity);
        }
        for cursor in &mut self.cursors {
            if cursor.live && cursor.subject == Some(entity) {
                cursor.live = false;
            }
            if cursor.activator == Some(entity) {
                cursor.activator = None;
            }
        }
        self.retain_live_timers();
    }

    /// In-place round restart: registers back to their initial values,
    /// every cursor and wait dropped, bindings and groups kept. The game
    /// re-emits whatever starts its round.
    pub fn reset(&mut self, time_ms: i32) {
        let _ = time_ms;
        for (value, info) in self.global_values.iter_mut().zip(&self.global_regs) {
            *value = info.initial;
        }
        let width = self.entity_regs_info.len();
        if width > 0 {
            for (i, value) in self.entity_values.iter_mut().enumerate() {
                *value = self.entity_regs_info[i % width].initial;
            }
        }
        self.cursors.clear();
        self.timers.clear();
        self.commands.queue.clear();
        self.work.clear();
        self.next_order = 0;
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
        if self.limits.max_recursion_depth == 0 {
            return DispatchReport {
                depth_capped: 1,
                ..DispatchReport::default()
            };
        }
        let mut budget = Budget {
            dispatch_left: self.limits.max_dispatch_per_emit as u32,
            emit_steps_left: self.limits.max_steps_per_emit,
            tick_steps_left: None,
            report: DispatchReport::default(),
            finished: 0,
            aborted: 0,
            budget_exhausted: false,
        };
        let recipients = match event.target {
            EventTarget::Entity(entity) => Recipients::Single(Some(entity)),
            EventTarget::Global => Recipients::Single(None),
            EventTarget::Group(group) => Recipients::Group {
                group,
                last: None,
                source: None,
            },
        };
        self.work.push(Work::Dispatch(DispatchFrame {
            recipients,
            event: event.event,
            activator: event.activator,
            depth: 1,
            current: None,
            handler: 0,
            started_any: false,
            started_on_current: false,
        }));
        self.process(registry, ctx, time_ms, rng, &mut budget);
        budget.report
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
        self.tick_seq = self.tick_seq.wrapping_add(1);
        let seq = self.tick_seq;
        // Wake due timers first; timers scheduled during this tick are
        // not popped until a later tick, so a zero wait yields.
        while let Some((due, order)) = self.timers.pop_due(time_ms) {
            if let Some(cursor) = self
                .cursors
                .iter_mut()
                .find(|c| c.live && c.order == order && c.wait == Wait::Until)
            {
                cursor.wait = Wait::Ready;
                cursor.ready_at = due;
            }
        }
        self.ready_scratch.clear();
        for (i, cursor) in self.cursors.iter().enumerate() {
            let ready = cursor.live
                && cursor.wait_tick < seq
                && matches!(cursor.wait, Wait::Ready | Wait::Pending | Wait::While);
            if ready {
                self.ready_scratch.push(i);
            }
        }
        let cursors = &self.cursors;
        self.ready_scratch
            .sort_by_key(|&i| (cursors[i].ready_at, cursors[i].order));
        let resumed = self.ready_scratch.len() as u32;
        // Push in reverse so the earliest ready cursor runs first.
        for i in (0..self.ready_scratch.len()).rev() {
            let at = self.ready_scratch[i];
            self.cursors[at].depth = 0;
            // Pending recalls its call step and While retests its
            // predicate: both resume as Ready at the same step.
            self.cursors[at].wait = Wait::Ready;
            let generation = self.cursors[at].generation;
            self.work.push(Work::Cursor(at, generation));
        }
        let mut budget = Budget {
            dispatch_left: self.limits.max_dispatch_per_emit as u32,
            emit_steps_left: self.limits.max_steps_per_emit,
            tick_steps_left: Some(self.limits.max_steps_per_tick),
            report: DispatchReport::default(),
            finished: 0,
            aborted: 0,
            budget_exhausted: false,
        };
        // Steps run by resumed cursors themselves are not charged to
        // the per-emit budget; only dispatch trees they start are.
        // The process loop distinguishes by cursor depth: depth 0 is
        // tick work, deeper is dispatch work.
        self.process(registry, ctx, time_ms, rng, &mut budget);
        TickReport {
            resumed,
            steps: budget.report.steps,
            finished: budget.finished,
            aborted: budget.aborted,
            budget_exhausted: budget.budget_exhausted,
            dispatch: budget.report,
        }
    }

    fn group_view(&self) -> GroupView<'_> {
        GroupView {
            groups: &self.groups,
        }
    }

    fn bound_at(&self, entity: EntityNum) -> Option<usize> {
        // `bound` is sorted by entity number at load and kept so by
        // bind/detach, so this is a binary search, not a scan a
        // fan-out pays per member.
        let at = self.bound.partition_point(|b| b.entity < entity);
        (self.bound.get(at).map(|b| b.entity) == Some(entity)).then_some(at)
    }

    /// Drops timers whose cursor is dead, reusing the ready-set
    /// scratch instead of allocating a live-order list per call.
    fn retain_live_timers(&mut self) {
        self.ready_scratch.clear();
        self.ready_scratch.extend(
            self.cursors
                .iter()
                .filter(|c| c.live)
                .map(|c| c.order as usize),
        );
        self.ready_scratch.sort_unstable();
        let live = &self.ready_scratch;
        self.timers
            .retain(|order| live.binary_search(&(*order as usize)).is_ok());
    }

    fn register_value(&self, reg: RegId, subject: Option<EntityNum>) -> Option<i32> {
        self.read_register(reg, subject)
    }

    fn process<Ctx, R: ScriptRng>(
        &mut self,
        registry: &mut ActionRegistry<Ctx>,
        ctx: &mut Ctx,
        time_ms: i32,
        rng: &mut R,
        budget: &mut Budget,
    ) {
        while let Some(work) = self.work.pop() {
            match work {
                Work::Cursor(at, generation) => {
                    self.run_cursor((at, generation), registry, ctx, time_ms, rng, budget)
                }
                Work::Dispatch(frame) => self.dispatch(frame, time_ms, budget),
                Work::Commands(queue, index, depth) => {
                    self.run_commands(queue, index, depth, time_ms, budget)
                }
            }
        }
    }

    fn run_commands(
        &mut self,
        mut queue: Vec<ScriptCommand>,
        index: usize,
        depth: u16,
        time_ms: i32,
        budget: &mut Budget,
    ) {
        let _ = time_ms;
        let Some(command) = queue.get(index).copied() else {
            queue.clear();
            if self.commands.queue.is_empty() {
                self.commands.queue = queue;
            }
            return;
        };
        // Remaining commands run after whatever this one starts.
        self.work.push(Work::Commands(queue, index + 1, depth));
        match command {
            ScriptCommand::Detach(entity) => self.detach_entity(entity),
            ScriptCommand::Emit(event) => {
                self.push_emit(event, depth + 1, budget);
            }
        }
    }

    /// Queues one dispatch tree, or drops it at the recursion cap.
    fn push_emit(&mut self, event: ScriptEvent, depth: u16, budget: &mut Budget) {
        if depth > self.limits.max_recursion_depth as u16 {
            budget.report.depth_capped += 1;
            return;
        }
        let recipients = match event.target {
            EventTarget::Entity(entity) => Recipients::Single(Some(entity)),
            EventTarget::Global => Recipients::Single(None),
            EventTarget::Group(group) => Recipients::Group {
                group,
                last: None,
                source: None,
            },
        };
        self.work.push(Work::Dispatch(DispatchFrame {
            recipients,
            event: event.event,
            activator: event.activator,
            depth,
            current: None,
            handler: 0,
            started_any: false,
            started_on_current: false,
        }));
    }

    fn dispatch(&mut self, mut frame: DispatchFrame, time_ms: i32, budget: &mut Budget) {
        loop {
            // Resolve the current recipient if needed.
            if frame.current.is_none() {
                match &mut frame.recipients {
                    Recipients::Single(entity) => {
                        frame.current = Some(*entity);
                        frame.handler = 0;
                        frame.started_on_current = false;
                    }
                    Recipients::Group {
                        group,
                        last,
                        source,
                    } => {
                        let members = self
                            .groups
                            .get(group.0 as usize)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        // Members are sorted; resume after `last`
                        // by binary search, not a scan from the
                        // start per member.
                        let at = members.partition_point(|e| last.is_some_and(|l| *e <= l));
                        let Some(entity) = members.get(at).copied() else {
                            return;
                        };
                        *last = Some(entity);
                        if *source == Some(entity) {
                            if !budget.charge_visit() {
                                budget.report.step_capped += 1;
                                return;
                            }
                            budget.report.self_skipped += 1;
                            continue;
                        }
                        frame.current = Some(Some(entity));
                        frame.handler = 0;
                        frame.started_on_current = false;
                    }
                }
            }
            let recipient = frame.current.expect("resolved above");
            // Next handler for this event on the recipient; each
            // handler checked and passed over charges the step
            // budget, so a recipient carrying many handlers for
            // other events cannot be scanned for free on every emit.
            let bound_index = recipient.and_then(|entity| self.bound_at(entity));
            let mut handler = None;
            loop {
                let entry = match recipient {
                    Some(_) => bound_index
                        .and_then(|at| self.bound[at].handlers.get(frame.handler))
                        .copied(),
                    None => self.global_handlers.get(frame.handler).copied(),
                };
                let Some((event, sequence)) = entry else {
                    break;
                };
                frame.handler += 1;
                if event == frame.event {
                    handler = Some(sequence);
                    break;
                }
                if !budget.charge_visit() {
                    budget.report.step_capped += 1;
                    return;
                }
            }
            let Some(sequence) = handler else {
                // A recipient with no handler for the event still
                // cost the walk; charge it so a wide fan-out over
                // handlerless members is budget-bounded.
                if !frame.started_on_current && !budget.charge_visit() {
                    budget.report.step_capped += 1;
                    return;
                }
                // Recipient done. A Targets fan-out stops if its
                // subject was detached during it (stock `!ent->inuse`).
                if let Recipients::Group {
                    source: Some(source),
                    ..
                } = frame.recipients
                    && frame.started_any
                    && self.bound_at(source).is_none()
                {
                    budget.report.source_detached += 1;
                    return;
                }
                match frame.recipients {
                    Recipients::Single(_) => return,
                    Recipients::Group { .. } => {
                        frame.current = None;
                        continue;
                    }
                }
            };
            if budget.dispatch_left == 0 {
                if !budget.charge_visit() {
                    budget.report.step_capped += 1;
                    return;
                }
                budget.report.dispatch_capped += 1;
                continue;
            }
            // OnBusy against a live cursor of the same sequence and
            // subject.
            let on_busy = self.sequences[sequence.0 as usize].on_busy;
            let existing = self
                .cursors
                .iter()
                .position(|c| c.live && c.sequence == sequence && c.subject == recipient);
            if let Some(at) = existing {
                match on_busy {
                    OnBusy::Ignore => {
                        if !budget.charge_visit() {
                            budget.report.step_capped += 1;
                            return;
                        }
                        budget.report.busy_ignored += 1;
                        continue;
                    }
                    OnBusy::Restart => {
                        self.cursors[at].live = false;
                        let order = self.cursors[at].order;
                        self.timers.retain(|o| *o != order);
                        budget.report.restarted += 1;
                    }
                    OnBusy::Parallel => {}
                }
            }
            if self.active() >= self.limits.max_active as usize {
                if !budget.charge_visit() {
                    budget.report.step_capped += 1;
                    return;
                }
                budget.report.active_full += 1;
                continue;
            }
            budget.dispatch_left -= 1;
            budget.report.started += 1;
            frame.started_any = true;
            frame.started_on_current = true;
            let order = self.next_order;
            self.next_order = self.next_order.wrapping_add(1);
            let mut cursor = Cursor {
                sequence,
                step: 0,
                subject: recipient,
                activator: frame.activator,
                order,
                wait: Wait::Ready,
                live: true,
                depth: frame.depth,
                ready_at: time_ms,
                wait_tick: self.tick_seq,
                generation: 0,
            };
            let at = match self.cursors.iter().position(|c| !c.live) {
                Some(at) => {
                    cursor.generation = self.cursors[at].generation.wrapping_add(1);
                    self.cursors[at] = cursor;
                    at
                }
                None => {
                    self.cursors.push(cursor);
                    self.cursors.len() - 1
                }
            };
            // This dispatch resumes after the started cursor yields.
            let generation = self.cursors[at].generation;
            self.work.push(Work::Dispatch(frame));
            self.work.push(Work::Cursor(at, generation));
            return;
        }
    }

    fn finish(&mut self, at: usize, aborted: bool, budget: &mut Budget) {
        self.cursors[at].live = false;
        if aborted {
            budget.aborted += 1;
        } else {
            budget.finished += 1;
        }
    }

    fn run_cursor<Ctx, R: ScriptRng>(
        &mut self,
        (at, generation): (usize, u32),
        registry: &mut ActionRegistry<Ctx>,
        ctx: &mut Ctx,
        time_ms: i32,
        rng: &mut R,
        budget: &mut Budget,
    ) {
        loop {
            let cursor = self.cursors[at];
            if cursor.generation != generation || !cursor.live || cursor.wait != Wait::Ready {
                return;
            }
            let sequence = self.sequences[cursor.sequence.0 as usize];
            if cursor.step >= sequence.len {
                self.finish(at, false, budget);
                return;
            }
            // Budgets: tick work (depth 0) charges the tick budget;
            // dispatch work charges both the per-emit step budget and,
            // inside a tick, the tick budget too.
            let tick_left = budget.tick_steps_left.unwrap_or(u32::MAX);
            if tick_left == 0 {
                budget.budget_exhausted = true;
                self.cursors[at].wait_tick = self.tick_seq;
                return;
            }
            if cursor.depth > 0 && budget.emit_steps_left == 0 {
                budget.report.step_capped += 1;
                self.cursors[at].wait_tick = self.tick_seq;
                return;
            }
            if let Some(left) = &mut budget.tick_steps_left {
                *left -= 1;
            }
            if cursor.depth > 0 {
                budget.emit_steps_left -= 1;
            }
            budget.report.steps += 1;
            let op = self.steps[sequence.first_step as usize + cursor.step as usize];
            match op {
                StepOp::Call(action, slice) => {
                    let outcome = if (action.0 as usize) < registry.action_count() {
                        let mut invocation = Invocation {
                            subject: cursor.subject,
                            activator: cursor.activator,
                            params: ValidatedParams {
                                values: &self.params[slice.start as usize
                                    ..slice.start as usize + slice.len as usize],
                                strings: &self.strings,
                            },
                            time_ms,
                            groups: GroupView {
                                groups: &self.groups,
                            },
                            commands: &mut self.commands,
                        };
                        registry.invoke(action, ctx, &mut invocation)
                    } else {
                        // A registry other than the one load compiled
                        // against: abort rather than panic.
                        crate::registry::StepOutcome::Abort
                    };
                    let queue = core::mem::take(&mut self.commands.queue);
                    match outcome {
                        crate::registry::StepOutcome::Done => {
                            self.cursors[at].step += 1;
                            if self.cursors[at].live && self.cursors[at].step >= sequence.len {
                                self.finish(at, false, budget);
                            } else if self.cursors[at].live {
                                self.work.push(Work::Cursor(at, generation));
                            }
                            if !queue.is_empty() {
                                self.work.push(Work::Commands(queue, 0, cursor.depth));
                            } else if self.commands.queue.is_empty() {
                                self.commands.queue = queue;
                            }
                            return;
                        }
                        crate::registry::StepOutcome::Pending => {
                            self.cursors[at].wait = Wait::Pending;
                            self.cursors[at].wait_tick = self.tick_seq;
                            self.cursors[at].ready_at = time_ms;
                            if !queue.is_empty() {
                                self.work.push(Work::Commands(queue, 0, cursor.depth));
                            } else if self.commands.queue.is_empty() {
                                self.commands.queue = queue;
                            }
                            return;
                        }
                        crate::registry::StepOutcome::Abort => {
                            self.finish(at, true, budget);
                            if !queue.is_empty() {
                                self.work.push(Work::Commands(queue, 0, cursor.depth));
                            } else if self.commands.queue.is_empty() {
                                self.commands.queue = queue;
                            }
                            return;
                        }
                    }
                }
                StepOp::WaitMs(wait) => {
                    self.cursors[at].step += 1;
                    self.schedule_wait(at, time_ms.saturating_add(wait));
                    return;
                }
                StepOp::WaitRange { min_ms, max_ms } => {
                    let wait = crate::timer::draw_range(rng, min_ms, max_ms);
                    self.cursors[at].step += 1;
                    self.schedule_wait(at, time_ms.saturating_add(wait));
                    return;
                }
                StepOp::WaitStock { wait_s, random_s } => {
                    let crandom = rng.crandom_stock();
                    let due = crate::timer::stock_next_think(time_ms, wait_s, random_s, crandom);
                    self.cursors[at].step += 1;
                    self.schedule_wait(at, due);
                    return;
                }
                StepOp::Emit {
                    target,
                    event,
                    pick_one,
                } => {
                    self.cursors[at].step += 1;
                    if self.cursors[at].step >= sequence.len {
                        // Tail emit: the sequence is done once the
                        // dispatch returns, so finish now. Otherwise
                        // an OnBusy::Ignore sequence emitting to itself
                        // as its last step (stock func_timer) would
                        // ignore its own re-arm.
                        self.finish(at, false, budget);
                    } else {
                        // The emitting cursor resumes after dispatch.
                        self.work.push(Work::Cursor(at, generation));
                    }
                    self.emit_step(cursor, target, event, pick_one, rng, budget);
                    return;
                }
                StepOp::Reg { reg, op } => {
                    self.cursors[at].step += 1;
                    if let Some(value) = self.register_value(reg, cursor.subject) {
                        let kind = if reg.entity_scope {
                            self.entity_regs_info[reg.index as usize].kind
                        } else {
                            self.global_regs[reg.index as usize].kind
                        };
                        let next = crate::program::apply_reg_op(kind, value, op);
                        let _ = self.write_register(reg, cursor.subject, next);
                    }
                }
                StepOp::Guard { reg, pred, on_fail } => {
                    let value = self.register_value(reg, cursor.subject);
                    if value.is_some_and(|v| crate::program::test_pred(v, pred)) {
                        self.cursors[at].step += 1;
                    } else {
                        match on_fail {
                            Some(to) => self.cursors[at].step = to,
                            None => {
                                self.finish(at, true, budget);
                                return;
                            }
                        }
                    }
                }
                StepOp::BranchIf { reg, pred, to } => {
                    let value = self.register_value(reg, cursor.subject);
                    if value.is_some_and(|v| crate::program::test_pred(v, pred)) {
                        self.cursors[at].step = to;
                    } else {
                        self.cursors[at].step += 1;
                    }
                }
                StepOp::WaitWhile { reg, pred } => {
                    let value = self.register_value(reg, cursor.subject);
                    if value.is_some_and(|v| crate::program::test_pred(v, pred)) {
                        self.cursors[at].wait = Wait::While;
                        self.cursors[at].wait_tick = self.tick_seq;
                        self.cursors[at].ready_at = time_ms;
                        return;
                    }
                    self.cursors[at].step += 1;
                }
                StepOp::Halt => {
                    self.finish(at, false, budget);
                    return;
                }
            }
        }
    }

    fn schedule_wait(&mut self, at: usize, due: i32) {
        self.cursors[at].wait = Wait::Until;
        self.cursors[at].wait_tick = self.tick_seq;
        self.cursors[at].ready_at = due;
        let order = self.cursors[at].order;
        if self.timers.schedule(due, order).is_err() {
            // Only reachable if dead cursors' timers filled the queue
            // (cancels retain theirs away, so this is belt and braces):
            // drop dead entries and retry, else stay ready next tick.
            self.retain_live_timers();
            if self.timers.schedule(due, order).is_err() {
                self.cursors[at].wait = Wait::Ready;
            }
        }
    }

    fn emit_step<R: ScriptRng>(
        &mut self,
        cursor: Cursor,
        target: Target,
        event: EventId,
        pick_one: bool,
        rng: &mut R,
        budget: &mut Budget,
    ) {
        let depth = cursor.depth + 1;
        if depth > self.limits.max_recursion_depth as u16 {
            budget.report.depth_capped += 1;
            return;
        }
        let frame = |recipients| DispatchFrame {
            recipients,
            event,
            activator: cursor.activator,
            depth,
            current: None,
            handler: 0,
            started_any: false,
            started_on_current: false,
        };
        match target {
            Target::Subject => {
                if let Some(subject) = cursor.subject {
                    self.work
                        .push(Work::Dispatch(frame(Recipients::Single(Some(subject)))));
                }
            }
            Target::Activator => {
                if let Some(activator) = cursor.activator {
                    self.work
                        .push(Work::Dispatch(frame(Recipients::Single(Some(activator)))));
                }
            }
            Target::Global => {
                self.work
                    .push(Work::Dispatch(frame(Recipients::Single(None))));
            }
            Target::Group(group) => {
                if pick_one {
                    self.pick_one(group, frame, rng);
                } else {
                    self.work.push(Work::Dispatch(frame(Recipients::Group {
                        group,
                        last: None,
                        source: None,
                    })));
                }
            }
            Target::Targets => {
                let Some(subject) = cursor.subject else {
                    return;
                };
                let Some(group) = self.bound_at(subject).and_then(|at| self.bound[at].target)
                else {
                    return;
                };
                if pick_one {
                    self.pick_one(group, frame, rng);
                } else {
                    self.work.push(Work::Dispatch(frame(Recipients::Group {
                        group,
                        last: None,
                        source: Some(subject),
                    })));
                }
            }
        }
    }

    /// Stock `G_PickTarget`: one of the first 32 members,
    /// `draw % n`, subject not excluded, no draw when empty.
    fn pick_one<R: ScriptRng>(
        &mut self,
        group: GroupId,
        frame: impl FnOnce(Recipients) -> DispatchFrame,
        rng: &mut R,
    ) {
        let members = self
            .groups
            .get(group.0 as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let n = members.len().min(32);
        if n == 0 {
            return;
        }
        let chosen = members[(rng.next_u32() % n as u32) as usize];
        self.work
            .push(Work::Dispatch(frame(Recipients::Single(Some(chosen)))));
    }
}
