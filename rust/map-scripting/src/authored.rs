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

use crate::json::{Json, JsonValue};
use crate::load::{DiagnosticKind, LoadDiagnostic, Severity};
use crate::schema::SchemaVersion;

/// The companion layout version this crate reads.
pub const COMPANION_FORMAT: u32 = 1;

/// The conventional companion path for a map name (`q3dm17` ->
/// `maps/q3dm17.script.json`). A game may read any path it likes.
pub fn companion_path(map: &str) -> String {
    alloc::format!("maps/{map}.script.json")
}

fn diagnostic(origin: Origin, kind: DiagnosticKind) -> LoadDiagnostic {
    LoadDiagnostic {
        severity: Severity::Error,
        origin,
        kind,
    }
}

fn shape(offset: usize, what: &'static str) -> LoadDiagnostic {
    diagnostic(
        Origin::Companion {
            byte_offset: offset,
        },
        DiagnosticKind::Shape(what),
    )
}

/// Where an authored item came from, for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Origin {
    #[default]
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
        Self::from_pairs_with_offsets(
            entity,
            entity_index,
            byte_offset,
            pairs
                .into_iter()
                .map(|(key, value)| (key, value, byte_offset)),
        )
    }

    /// [`EntityBinding::from_pairs`] with each pair's own byte offset
    /// in the lump (the key's offset), so a handler diagnostic points
    /// at its `on_<event>` key rather than the entity's opening
    /// brace. `byte_offset` remains the entity's own origin.
    pub fn from_pairs_with_offsets<I>(
        entity: EntityNum,
        entity_index: usize,
        byte_offset: usize,
        pairs: I,
    ) -> Result<EntityBinding<'a>, LoadDiagnostic>
    where
        I: IntoIterator<Item = (&'a [u8], &'a [u8], usize)>,
    {
        let origin = Origin::Lump {
            entity_index,
            byte_offset,
        };
        let mut binding = EntityBinding {
            entity,
            targetnames: Vec::new(),
            target: None,
            scriptname: None,
            handlers: Vec::new(),
            origin,
        };
        for (key, value, pair_offset) in pairs {
            let pair_origin = Origin::Lump {
                entity_index,
                byte_offset: pair_offset,
            };
            let is_on = key.len() >= 3 && key[..3].eq_ignore_ascii_case(b"on_");
            if !is_on
                && !key.eq_ignore_ascii_case(b"targetname")
                && !key.eq_ignore_ascii_case(b"target")
                && !key.eq_ignore_ascii_case(b"scriptname")
            {
                continue;
            }
            let Ok(value) = core::str::from_utf8(value) else {
                return Err(diagnostic(pair_origin, DiagnosticKind::NotUtf8));
            };
            if key.eq_ignore_ascii_case(b"targetname") {
                binding.targetnames.push(Cow::Borrowed(value));
            } else if key.eq_ignore_ascii_case(b"target") {
                // Last wins, as the stock field table applies pairs
                // in order (`G_ParseField`).
                binding.target = Some(Cow::Borrowed(value));
            } else if key.eq_ignore_ascii_case(b"scriptname") {
                binding.scriptname = Some(Cow::Borrowed(value));
            } else {
                let Ok(event) = core::str::from_utf8(&key[3..]) else {
                    return Err(diagnostic(pair_origin, DiagnosticKind::NotUtf8));
                };
                // Keys compare case-insensitively in stock, so the
                // event suffix is folded to the registry's spelling.
                let event = if event.bytes().any(|b| b.is_ascii_uppercase()) {
                    Cow::Owned(event.to_ascii_lowercase())
                } else {
                    Cow::Borrowed(event)
                };
                binding.handlers.push(AuthoredHandler {
                    event,
                    sequence: Cow::Borrowed(value),
                    origin: pair_origin,
                });
            }
        }
        Ok(binding)
    }
}

/// A map's authored logic from every source, not yet validated.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AuthoredScript<'a> {
    /// The vocabulary version the companion was authored against;
    /// `None` for lump-only or game-built logic.
    pub requires: Option<SchemaVersion>,
    /// Where `requires` was stated, for its diagnostic; the
    /// companion `schema` value's offset, or `Game` when game code
    /// set the version itself.
    pub requires_origin: Origin,
    pub registers: Vec<RegisterDecl<'a>>,
    pub sequences: Vec<AuthoredSequence<'a>>,
    pub bindings: Vec<EntityBinding<'a>>,
    /// Companion bindings by name, resolved against `bindings`'
    /// `scriptname`/`targetname` at load: `(name or None for global,
    /// handlers)`.
    pub named_bindings: Vec<(Option<Cow<'a, str>>, Vec<AuthoredHandler<'a>>)>,
}

fn check_keys(
    value: &Json<'_>,
    allowed: &[&str],
    what: &'static str,
) -> Result<(), LoadDiagnostic> {
    let JsonValue::Object(members) = &value.value else {
        return Err(shape(value.offset, what));
    };
    for (key, _) in members {
        if !allowed.iter().any(|a| key.is(a)) {
            return Err(shape(key.offset, what));
        }
    }
    Ok(())
}

fn req<'a, 'x>(
    value: &'x Json<'a>,
    key: &str,
    what: &'static str,
) -> Result<&'x Json<'a>, LoadDiagnostic> {
    value.get(key).ok_or_else(|| shape(value.offset, what))
}

fn text<'a>(value: &Json<'a>, what: &'static str) -> Result<Cow<'a, str>, LoadDiagnostic> {
    value
        .as_str()
        .map(|s| s.text())
        .ok_or_else(|| shape(value.offset, what))
}

fn integer(value: &Json<'_>, what: &'static str) -> Result<i32, LoadDiagnostic> {
    value.as_i32().ok_or_else(|| shape(value.offset, what))
}

fn float(value: &Json<'_>, what: &'static str) -> Result<f32, LoadDiagnostic> {
    value.as_f32().ok_or_else(|| shape(value.offset, what))
}

fn bit_index(value: &Json<'_>, what: &'static str) -> Result<u8, LoadDiagnostic> {
    // Values past 31 load so load validation can report them as
    // BadRegisterOp against the register; only a value that cannot
    // be stored at all is a shape error here.
    let v = integer(value, what)?;
    u8::try_from(v).map_err(|_| shape(value.offset, what))
}

fn step_scope(value: Option<&Json<'_>>) -> Result<Scope, LoadDiagnostic> {
    match value {
        None => Ok(Scope::Global),
        Some(v) => {
            let name = text(v, "scope")?;
            match name.as_ref() {
                "global" => Ok(Scope::Global),
                "subject" => Ok(Scope::Subject),
                _ => Err(shape(v.offset, "scope")),
            }
        }
    }
}

fn parse_pred<'a>(value: &Json<'a>) -> Result<(Scope, Cow<'a, str>, Pred), LoadDiagnostic> {
    check_keys(
        value,
        &[
            "reg",
            "scope",
            "eq",
            "ne",
            "lt",
            "le",
            "gt",
            "ge",
            "bit_set",
            "bit_clear",
        ],
        "guard",
    )?;
    let reg = text(req(value, "reg", "guard reg")?, "guard reg")?;
    let scope = step_scope(value.get("scope"))?;
    let mut pred = None;
    for (key, make) in [
        ("eq", Pred::Eq as fn(i32) -> Pred),
        ("ne", Pred::Ne),
        ("lt", Pred::Lt),
        ("le", Pred::Le),
        ("gt", Pred::Gt),
        ("ge", Pred::Ge),
    ] {
        if let Some(v) = value.get(key) {
            if pred.is_some() {
                return Err(shape(value.offset, "guard"));
            }
            pred = Some(make(integer(v, "guard")?));
        }
    }
    for (key, make) in [
        ("bit_set", Pred::BitSet as fn(u8) -> Pred),
        ("bit_clear", Pred::BitClear),
    ] {
        if let Some(v) = value.get(key) {
            if pred.is_some() {
                return Err(shape(value.offset, "guard"));
            }
            pred = Some(make(bit_index(v, "guard")?));
        }
    }
    let pred = pred.ok_or_else(|| shape(value.offset, "guard"))?;
    Ok((scope, reg, pred))
}

fn parse_arg<'a>(value: &Json<'a>) -> Result<AuthoredArg<'a>, LoadDiagnostic> {
    match &value.value {
        JsonValue::Bool(b) => Ok(AuthoredArg::Bool(*b)),
        JsonValue::String(_) => Ok(AuthoredArg::Text(text(value, "arg")?)),
        JsonValue::Number(_) => {
            if let Some(v) = value.as_i32() {
                Ok(AuthoredArg::Int(v))
            } else {
                Ok(AuthoredArg::Float(float(value, "arg")?))
            }
        }
        JsonValue::Array(parts) if parts.len() == 3 => {
            let mut v = [0.0f32; 3];
            for (slot, part) in v.iter_mut().zip(parts) {
                *slot = float(part, "arg")?;
            }
            Ok(AuthoredArg::Vec3(v))
        }
        _ => Err(shape(value.offset, "arg")),
    }
}

fn parse_step<'a>(value: &Json<'a>) -> Result<AuthoredStep<'a>, LoadDiagnostic> {
    let JsonValue::Object(members) = &value.value else {
        return Err(shape(value.offset, "step"));
    };
    const PRIMARY: &[&str] = &[
        "call",
        "wait_ms",
        "wait_range",
        "wait_stock",
        "emit",
        "reg",
        "guard",
        "branch_if",
        "wait_while",
        "label",
        "halt",
    ];
    const MODIFIERS: &[&str] = &[
        "args",
        "to",
        "pick_one",
        "else",
        "scope",
        "set",
        "add",
        "bit_set",
        "bit_clear",
    ];
    for (key, _) in members {
        if !PRIMARY.iter().any(|p| key.is(p)) && !MODIFIERS.iter().any(|m| key.is(m)) {
            return Err(shape(key.offset, "step"));
        }
    }
    let primaries: Vec<&str> = PRIMARY
        .iter()
        .copied()
        .filter(|p| value.get(p).is_some())
        .collect();
    if primaries.len() != 1 {
        return Err(shape(value.offset, "step"));
    }
    let primary = primaries[0];
    let allowed_modifiers: &[&str] = match primary {
        "call" => &["args"],
        "emit" => &["to", "pick_one"],
        "guard" => &["else"],
        "branch_if" => &["to"],
        "reg" => &["scope", "set", "add", "bit_set", "bit_clear"],
        _ => &[],
    };
    for (key, _) in members {
        if MODIFIERS.iter().any(|m| key.is(m)) && !allowed_modifiers.iter().any(|m| key.is(m)) {
            return Err(shape(key.offset, "step"));
        }
    }
    let op = match primary {
        "call" => {
            let action = text(req(value, "call", "call")?, "call")?;
            let mut args = Vec::new();
            if let Some(args_value) = value.get("args") {
                let JsonValue::Object(entries) = &args_value.value else {
                    return Err(shape(args_value.offset, "args"));
                };
                for (name, arg) in entries {
                    args.push((name.text(), parse_arg(arg)?));
                }
            }
            AuthoredOp::Call { action, args }
        }
        "wait_ms" => AuthoredOp::WaitMs(integer(req(value, "wait_ms", "wait_ms")?, "wait_ms")?),
        "wait_range" => {
            let range = req(value, "wait_range", "wait_range")?;
            let parts = range
                .as_array()
                .ok_or_else(|| shape(range.offset, "wait_range"))?;
            if parts.len() != 2 {
                return Err(shape(range.offset, "wait_range"));
            }
            AuthoredOp::WaitRange {
                min_ms: integer(&parts[0], "wait_range")?,
                max_ms: integer(&parts[1], "wait_range")?,
            }
        }
        "wait_stock" => {
            let range = req(value, "wait_stock", "wait_stock")?;
            let parts = range
                .as_array()
                .ok_or_else(|| shape(range.offset, "wait_stock"))?;
            if parts.len() != 2 {
                return Err(shape(range.offset, "wait_stock"));
            }
            AuthoredOp::WaitStock {
                wait_s: float(&parts[0], "wait_stock")?,
                random_s: float(&parts[1], "wait_stock")?,
            }
        }
        "emit" => {
            let event = text(req(value, "emit", "emit")?, "emit")?;
            let to_value = req(value, "to", "emit to")?;
            let to = if let Some(name) = to_value.as_str() {
                match name.text().as_ref() {
                    "subject" => AuthoredTarget::Subject,
                    "activator" => AuthoredTarget::Activator,
                    "targets" => AuthoredTarget::Targets,
                    "global" => AuthoredTarget::Global,
                    _ => return Err(shape(to_value.offset, "emit to")),
                }
            } else {
                check_keys(to_value, &["group"], "emit to")?;
                AuthoredTarget::Group(text(req(to_value, "group", "emit to")?, "emit to")?)
            };
            let pick_one = match value.get("pick_one") {
                Some(v) => v.as_bool().ok_or_else(|| shape(v.offset, "pick_one"))?,
                None => false,
            };
            AuthoredOp::Emit {
                to,
                event,
                pick_one,
            }
        }
        "reg" => {
            let reg = text(req(value, "reg", "reg")?, "reg")?;
            let scope = step_scope(value.get("scope"))?;
            let mut op = None;
            if let Some(v) = value.get("set") {
                op = Some(RegOp::Set(integer(v, "reg")?));
            }
            if let Some(v) = value.get("add") {
                if op.is_some() {
                    return Err(shape(value.offset, "reg"));
                }
                op = Some(RegOp::Add(integer(v, "reg")?));
            }
            if let Some(v) = value.get("bit_set") {
                if op.is_some() {
                    return Err(shape(value.offset, "reg"));
                }
                op = Some(RegOp::SetBit(bit_index(v, "reg")?));
            }
            if let Some(v) = value.get("bit_clear") {
                if op.is_some() {
                    return Err(shape(value.offset, "reg"));
                }
                op = Some(RegOp::ClearBit(bit_index(v, "reg")?));
            }
            let op = op.ok_or_else(|| shape(value.offset, "reg"))?;
            AuthoredOp::Reg { scope, reg, op }
        }
        "guard" => {
            let (scope, reg, pred) = parse_pred(req(value, "guard", "guard")?)?;
            let on_fail = match value.get("else") {
                None => OnFail::Abort,
                Some(v) if v.as_str().is_some_and(|s| s.is("abort")) => OnFail::Abort,
                Some(v) => {
                    check_keys(v, &["skip_to"], "guard else")?;
                    OnFail::SkipTo(text(req(v, "skip_to", "guard else")?, "guard else")?)
                }
            };
            AuthoredOp::Guard {
                scope,
                reg,
                pred,
                on_fail,
            }
        }
        "branch_if" => {
            let (scope, reg, pred) = parse_pred(req(value, "branch_if", "branch_if")?)?;
            let to = text(req(value, "to", "branch_if to")?, "branch_if to")?;
            AuthoredOp::BranchIf {
                scope,
                reg,
                pred,
                to,
            }
        }
        "wait_while" => {
            let (scope, reg, pred) = parse_pred(req(value, "wait_while", "wait_while")?)?;
            AuthoredOp::WaitWhile { scope, reg, pred }
        }
        "label" => AuthoredOp::Label(text(req(value, "label", "label")?, "label")?),
        _ => {
            // "halt"
            let v = req(value, "halt", "halt")?;
            if v.as_bool() != Some(true) {
                return Err(shape(v.offset, "halt"));
            }
            AuthoredOp::Halt
        }
    };
    Ok(AuthoredStep {
        op,
        origin: Origin::Companion {
            byte_offset: value.offset,
        },
    })
}

impl<'a> AuthoredScript<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads a companion document (format above) and appends its
    /// registers, sequences and bindings. Shape errors carry the byte
    /// offset of the offending value and refuse the whole document,
    /// leaving the script unchanged, under either load policy: shape
    /// is the file's grammar, and the lenient smallest-unit dropping
    /// in [`crate::load`] applies to load's own findings, not to a
    /// document that does not parse into units at all.
    pub fn add_companion(
        &mut self,
        bytes: &'a [u8],
        limits: crate::json::JsonLimits,
    ) -> Result<(), LoadDiagnostic> {
        let root = crate::json::parse(bytes, limits).map_err(|e| {
            diagnostic(
                Origin::Companion {
                    byte_offset: e.offset,
                },
                DiagnosticKind::Json(e),
            )
        })?;
        check_keys(
            &root,
            &["format", "schema", "registers", "sequences", "bindings"],
            "companion",
        )?;
        match root.get("format") {
            Some(format) if format.as_i32() == Some(COMPANION_FORMAT as i32) => {}
            Some(format) => {
                return Err(diagnostic(
                    Origin::Companion {
                        byte_offset: format.offset,
                    },
                    DiagnosticKind::UnknownFormat,
                ));
            }
            None => {
                return Err(diagnostic(
                    Origin::Companion {
                        byte_offset: root.offset,
                    },
                    DiagnosticKind::UnknownFormat,
                ));
            }
        }
        // Parse into temporaries first: a shape error leaves the
        // script exactly as it was.
        let mut requires = None;
        let mut requires_origin = Origin::Game;
        if let Some(schema) = root.get("schema") {
            requires_origin = Origin::Companion {
                byte_offset: schema.offset,
            };
            let pair = schema
                .as_array()
                .ok_or_else(|| shape(schema.offset, "schema"))?;
            if pair.len() != 2 {
                return Err(shape(schema.offset, "schema"));
            }
            let part = |v: &Json<'_>| -> Result<u16, LoadDiagnostic> {
                v.as_i32()
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or_else(|| shape(v.offset, "schema"))
            };
            requires = Some(SchemaVersion::new(part(&pair[0])?, part(&pair[1])?));
        }
        let mut registers = Vec::new();
        if let Some(values) = root.get("registers") {
            for decl in values
                .as_array()
                .ok_or_else(|| shape(values.offset, "registers"))?
            {
                check_keys(
                    decl,
                    &["name", "scope", "kind", "initial", "min", "max"],
                    "register",
                )?;
                let name = text(req(decl, "name", "register name")?, "register name")?;
                let scope = match decl.get("scope") {
                    None => Scope::Global,
                    Some(v) => match text(v, "register scope")?.as_ref() {
                        "global" => Scope::Global,
                        "entity" => Scope::Subject,
                        _ => return Err(shape(v.offset, "register scope")),
                    },
                };
                let kind_value = req(decl, "kind", "register kind")?;
                let kind = match text(kind_value, "register kind")?.as_ref() {
                    "int" => RegisterKind::Int {
                        min: match decl.get("min") {
                            Some(v) => integer(v, "register min")?,
                            None => i32::MIN,
                        },
                        max: match decl.get("max") {
                            Some(v) => integer(v, "register max")?,
                            None => i32::MAX,
                        },
                    },
                    "bits" => {
                        if decl.get("min").is_some() || decl.get("max").is_some() {
                            return Err(shape(decl.offset, "register"));
                        }
                        RegisterKind::Bits
                    }
                    _ => return Err(shape(kind_value.offset, "register kind")),
                };
                let initial = match decl.get("initial") {
                    Some(v) => integer(v, "register initial")?,
                    None => 0,
                };
                registers.push(RegisterDecl {
                    name,
                    scope,
                    kind,
                    initial,
                    origin: Origin::Companion {
                        byte_offset: decl.offset,
                    },
                });
            }
        }
        let mut sequences = Vec::new();
        if let Some(values) = root.get("sequences") {
            for sequence in values
                .as_array()
                .ok_or_else(|| shape(values.offset, "sequences"))?
            {
                check_keys(sequence, &["name", "on_busy", "steps"], "sequence")?;
                let name = text(req(sequence, "name", "sequence name")?, "sequence name")?;
                let on_busy = match sequence.get("on_busy") {
                    None => OnBusy::Parallel,
                    Some(v) => match text(v, "on_busy")?.as_ref() {
                        "parallel" => OnBusy::Parallel,
                        "ignore" => OnBusy::Ignore,
                        "restart" => OnBusy::Restart,
                        _ => return Err(shape(v.offset, "on_busy")),
                    },
                };
                let steps_value = req(sequence, "steps", "sequence steps")?;
                let steps = steps_value
                    .as_array()
                    .ok_or_else(|| shape(steps_value.offset, "sequence steps"))?
                    .iter()
                    .map(parse_step)
                    .collect::<Result<Vec<_>, _>>()?;
                sequences.push(AuthoredSequence {
                    name,
                    on_busy,
                    steps,
                    origin: Origin::Companion {
                        byte_offset: sequence.offset,
                    },
                });
            }
        }
        let mut named_bindings = Vec::new();
        if let Some(values) = root.get("bindings") {
            for binding in values
                .as_array()
                .ok_or_else(|| shape(values.offset, "bindings"))?
            {
                check_keys(binding, &["entity", "on"], "binding")?;
                let entity_value = req(binding, "entity", "binding entity")?;
                let entity = if matches!(entity_value.value, JsonValue::Null) {
                    None
                } else {
                    Some(text(entity_value, "binding entity")?)
                };
                let on = req(binding, "on", "binding on")?;
                let JsonValue::Object(entries) = &on.value else {
                    return Err(shape(on.offset, "binding on"));
                };
                let mut handlers = Vec::new();
                for (event, sequence) in entries {
                    handlers.push(AuthoredHandler {
                        event: event.text(),
                        sequence: text(sequence, "binding on")?,
                        origin: Origin::Companion {
                            byte_offset: sequence.offset,
                        },
                    });
                }
                named_bindings.push((entity, handlers));
            }
        }
        if requires.is_some() {
            self.requires = requires;
            self.requires_origin = requires_origin;
        }
        self.registers.extend(registers);
        self.sequences.extend(sequences);
        self.named_bindings.extend(named_bindings);
        Ok(())
    }
}
