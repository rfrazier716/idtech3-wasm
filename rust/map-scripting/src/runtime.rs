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

use alloc::borrow::Cow;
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
}

impl Groups {
    fn find(&self, pool: &StringPool, name: &str) -> Option<GroupId> {
        self.infos
            .iter()
            .position(|g| pool.get(g.name).eq_ignore_ascii_case(name.as_bytes()))
            .map(|i| GroupId(i as u32))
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
        if let Some(id) = self.find(pool, name) {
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
    kind: RegisterKind,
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
                // AuthoredScript carries no origin for `requires`;
                // it comes from the companion schema key.
                Origin::Companion { byte_offset: 0 },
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
        let mut seen_register_names: Vec<&str> = Vec::new();
        for (index, decl) in script.registers.iter().enumerate() {
            let order = (1, index, 0);
            if seen_register_names.contains(&decl.name.as_ref()) {
                diags.push(pending(
                    order,
                    Severity::Error,
                    decl.origin,
                    DiagnosticKind::DuplicateRegister,
                ));
                report.dropped_registers += 1;
                continue;
            }
            seen_register_names.push(decl.name.as_ref());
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
                kind: decl.kind,
                scope: decl.scope,
            });
        }
        let resolve_register =
            |pool: &StringPool, scope: Scope, name: &str| -> Result<RegId, DiagnosticKind> {
                match kept_registers
                    .iter()
                    .find(|r| pool.get(r.name) == name.as_bytes())
                {
                    Some(r) if r.scope == scope => Ok(r.id),
                    Some(_) => Err(DiagnosticKind::BadRegisterOp),
                    None => Err(DiagnosticKind::UnknownRegister),
                }
            };
        let register_kind = |id: RegId| -> RegisterKind {
            kept_registers
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.kind)
                .unwrap_or(RegisterKind::Bits)
        };

        // Merge entity bindings (one entity may be bound in pieces)
        // and collect groups and membership.
        let mut merged: Vec<MergedBinding<'_>> = Vec::new();
        let mut groups = Groups { infos: Vec::new() };
        for (index, binding) in script.bindings.iter().enumerate() {
            let at = match merged.iter().position(|m| m.entity == binding.entity) {
                Some(at) => at,
                None => {
                    merged.push(MergedBinding {
                        entity: binding.entity,
                        target: None,
                        scriptname: None,
                        handlers: Vec::new(),
                    });
                    merged.len() - 1
                }
            };
            for targetname in &binding.targetnames {
                match groups.mention(&mut pool, limits, targetname, binding.origin, true) {
                    Ok(id) => {
                        let members = &mut groups.infos[id.0 as usize].members;
                        if !members.contains(&binding.entity) {
                            members.push(binding.entity);
                        }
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
        }

        // Sequences.
        let mut sequences: Vec<CompiledSequence> = Vec::new();
        let mut steps: Vec<StepOp> = Vec::new();
        let mut params: Vec<ParamValue> = Vec::new();
        let mut kept_sequence_names: Vec<&str> = Vec::new();
        let mut all_sequence_names: Vec<&str> = Vec::new();
        for (index, sequence) in script.sequences.iter().enumerate() {
            if all_sequence_names.contains(&sequence.name.as_ref()) {
                diags.push(pending(
                    (2, index, 0),
                    Severity::Error,
                    sequence.origin,
                    DiagnosticKind::DuplicateSequence,
                ));
                report.dropped_sequences += 1;
                continue;
            }
            all_sequence_names.push(sequence.name.as_ref());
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
            let mut labels: Vec<(&str, usize)> = Vec::new();
            let mut compiled_index = 0usize;
            let mut sequence_ok = true;
            for (step_index, step) in sequence.steps.iter().enumerate() {
                match &step.op {
                    AuthoredOp::Label(name) => {
                        if labels.iter().any(|(n, _)| *n == name.as_ref()) {
                            diags.push(pending(
                                (2, index, step_index),
                                Severity::Error,
                                step.origin,
                                DiagnosticKind::DuplicateLabel,
                            ));
                            sequence_ok = false;
                        } else {
                            labels.push((name.as_ref(), compiled_index));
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
                match labels.iter().find(|(n, _)| *n == name) {
                    None => {
                        diags.push(pending(
                            order,
                            Severity::Error,
                            origin,
                            DiagnosticKind::UnknownLabel,
                        ));
                        None
                    }
                    Some((_, target)) if *target <= at => {
                        diags.push(pending(
                            order,
                            Severity::Error,
                            origin,
                            DiagnosticKind::BackwardBranch,
                        ));
                        None
                    }
                    Some((_, target)) => u16::try_from(*target).ok(),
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
                        let reg_id = match resolve_register(&pool, *scope, reg) {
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
                        let reg_id = match resolve_register(&pool, *scope, reg) {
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
                        let reg_id = match resolve_register(&pool, *scope, reg) {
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
                        let reg_id = match resolve_register(&pool, *scope, reg) {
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
        let sequence_id = |name: &str| -> Option<SequenceId> {
            kept_sequence_names
                .iter()
                .position(|n| *n == name)
                .map(|i| SequenceId(i as u16))
        };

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
            if sequence.is_none() && !all_sequence_names.contains(&handler.sequence.as_ref()) {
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
        for (index, (name, handlers)) in script.named_bindings.iter().enumerate() {
            let recipients: Option<Vec<usize>> = match name {
                None => None,
                Some(name) => {
                    if let Some(at) = merged.iter().position(|m| {
                        m.scriptname
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(name))
                    }) {
                        Some(vec![at])
                    } else if let Some(group) = groups.find(&pool, name) {
                        let members = &groups.infos[group.0 as usize].members;
                        if members.is_empty() {
                            Some(Vec::new())
                        } else {
                            Some(
                                members
                                    .iter()
                                    .filter_map(|entity| {
                                        merged.iter().position(|m| m.entity == *entity)
                                    })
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
        {
            let entity_handlers = |entity: EntityNum, event: EventId| -> Vec<SequenceId> {
                merged
                    .iter()
                    .position(|m| m.entity == entity)
                    .map(|at| {
                        bound_handlers[at]
                            .iter()
                            .filter(|(e, _)| *e == event)
                            .map(|(_, s)| *s)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let mut edges: Vec<Vec<usize>> = sequences.iter().map(|_| Vec::new()).collect();
            let mut contexts: Vec<(Option<EntityNum>, SequenceId)> = Vec::new();
            for (at, binding) in merged.iter().enumerate() {
                for (_, sequence) in &bound_handlers[at] {
                    contexts.push((Some(binding.entity), *sequence));
                }
            }
            for (_, sequence) in &global_handlers {
                contexts.push((None, *sequence));
            }
            for (subject, sequence) in contexts {
                let compiled = &sequences[sequence.0 as usize];
                let range = compiled.first_step as usize
                    ..compiled.first_step as usize + compiled.len as usize;
                for step in &steps[range] {
                    match step {
                        StepOp::WaitMs(_)
                        | StepOp::WaitRange { .. }
                        | StepOp::WaitStock { .. }
                        | StepOp::WaitWhile { .. } => break,
                        StepOp::Emit { target, event, .. } => {
                            let recipients: Vec<SequenceId> = match target {
                                Target::Subject => subject
                                    .map(|entity| entity_handlers(entity, *event))
                                    .unwrap_or_default(),
                                Target::Activator => Vec::new(),
                                Target::Targets => subject
                                    .and_then(|entity| {
                                        merged
                                            .iter()
                                            .find(|m| m.entity == entity)
                                            .and_then(|m| m.target)
                                    })
                                    .map(|group| {
                                        groups.infos[group.0 as usize]
                                            .members
                                            .iter()
                                            .flat_map(|entity| entity_handlers(*entity, *event))
                                            .collect()
                                    })
                                    .unwrap_or_default(),
                                Target::Group(group) => groups.infos[group.0 as usize]
                                    .members
                                    .iter()
                                    .flat_map(|entity| entity_handlers(*entity, *event))
                                    .collect(),
                                Target::Global => global_handlers
                                    .iter()
                                    .filter(|(e, _)| e == event)
                                    .map(|(_, s)| *s)
                                    .collect(),
                            };
                            for recipient in recipients {
                                let edge = &mut edges[sequence.0 as usize];
                                if !edge.contains(&(recipient.0 as usize)) {
                                    edge.push(recipient.0 as usize);
                                }
                            }
                        }
                        _ => {}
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
                    diags.push(pending(
                        (6, first, 0),
                        Severity::Warning,
                        origin,
                        DiagnosticKind::ZeroDelayCycle,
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
            cursors: Vec::new(),
            timers: TimerQueue::with_capacity(limits.max_active as usize),
            commands: ScriptCommands::default(),
            next_order: 0,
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
