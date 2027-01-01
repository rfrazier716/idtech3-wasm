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
use crate::catalog::{CatalogAction, CatalogAlias, CatalogDefault, CatalogKind, CatalogParam};
use crate::runtime::Invocation;
use crate::schema::{ActionSpec, ParamDefault, ParamKind, SchemaVersion};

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

/// Action, alias and event names: `[a-z0-9_]`, 1..=64 bytes. The
/// lowercase-only rule keeps map data, catalog and code spelling one
/// name one way; resolution is exact and case-sensitive.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn valid_param(spec: &ActionSpec, param: &crate::schema::ParamSpec) -> bool {
    // Parameter names are ASCII labels matched exactly in map data;
    // unlike action names they may use upper case.
    if param.name.is_empty() || param.name.len() > 64 || !param.name.is_ascii() {
        return false;
    }
    let _ = spec;
    match param.kind {
        ParamKind::Int { min, max } => {
            min <= max
                && match param.default {
                    None => true,
                    Some(ParamDefault::Int(v)) => (min..=max).contains(&v),
                    Some(_) => false,
                }
        }
        ParamKind::Float { min, max } => {
            min.is_finite()
                && max.is_finite()
                && min <= max
                && match param.default {
                    None => true,
                    Some(ParamDefault::Float(v)) => v.is_finite() && (min..=max).contains(&v),
                    Some(_) => false,
                }
        }
        ParamKind::Bool => matches!(param.default, None | Some(ParamDefault::Bool(_))),
        ParamKind::Enum(names) => {
            !names.is_empty()
                && names.len() <= u16::MAX as usize + 1
                && names
                    .iter()
                    .all(|n| !n.is_empty() && n.len() <= 64 && n.is_ascii())
                && names
                    .iter()
                    .enumerate()
                    .all(|(i, n)| !names[..i].contains(n))
                && match param.default {
                    None => true,
                    Some(ParamDefault::Enum(i)) => (i as usize) < names.len(),
                    Some(_) => false,
                }
        }
        ParamKind::EntityRef => matches!(param.default, None | Some(ParamDefault::NoEntity)),
        ParamKind::Str { max_len } => {
            max_len > 0
                && match param.default {
                    None => true,
                    Some(ParamDefault::Str(v)) => v.len() <= max_len as usize,
                    Some(_) => false,
                }
        }
        ParamKind::Vec3 => match param.default {
            None => true,
            Some(ParamDefault::Vec3(v)) => v.iter().all(|c| c.is_finite()),
            Some(_) => false,
        },
    }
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
        if !valid_name(spec.name) {
            return Err(RegistryError::BadName(spec.name));
        }
        if self.name_taken(spec.name) {
            return Err(RegistryError::DuplicateName(spec.name));
        }
        if spec.params.len() > u16::MAX as usize {
            return Err(RegistryError::BadParam {
                action: spec.name,
                param: spec.params[0].name,
            });
        }
        for (i, param) in spec.params.iter().enumerate() {
            if spec.params[..i].iter().any(|q| q.name == param.name) {
                return Err(RegistryError::DuplicateParam {
                    action: spec.name,
                    param: param.name,
                });
            }
            if !valid_param(&spec, param) {
                return Err(RegistryError::BadParam {
                    action: spec.name,
                    param: param.name,
                });
            }
        }
        if self.actions.len() > u16::MAX as usize {
            return Err(RegistryError::Full);
        }
        let id = ActionId(self.actions.len() as u16);
        self.actions.push(Entry {
            spec,
            handler: Box::new(handler),
        });
        Ok(id)
    }

    fn name_taken(&self, name: &str) -> bool {
        self.actions.iter().any(|e| e.spec.name == name)
            || self.aliases.iter().any(|(a, _, _)| *a == name)
            || self.events.contains(&name)
    }

    /// Keeps `old` resolving to `target` for maps authored before
    /// `since`. A map using it loads with a deprecation warning.
    pub fn alias(
        &mut self,
        old: &'static str,
        target: &'static str,
        since: SchemaVersion,
    ) -> Result<(), RegistryError> {
        if !valid_name(old) {
            return Err(RegistryError::BadName(old));
        }
        if self.name_taken(old) {
            return Err(RegistryError::DuplicateName(old));
        }
        let Some(id) = self
            .actions
            .iter()
            .position(|e| e.spec.name == target)
            .map(|i| ActionId(i as u16))
        else {
            return Err(RegistryError::UnknownAliasTarget(target));
        };
        self.aliases.push((old, id, since));
        Ok(())
    }

    /// Declares an event name the game's code emits (`death`,
    /// `trigger`, `built`). Maps bind handlers to declared events only.
    pub fn declare_event(&mut self, name: &'static str) -> Result<EventId, RegistryError> {
        if !valid_name(name) {
            return Err(RegistryError::BadName(name));
        }
        if self.name_taken(name) {
            return Err(RegistryError::DuplicateName(name));
        }
        if self.events.len() > u16::MAX as usize {
            return Err(RegistryError::Full);
        }
        let id = EventId(self.events.len() as u16);
        self.events.push(name);
        Ok(id)
    }

    /// The action for a name or alias, with the alias's `since` when
    /// the name is an alias.
    pub fn resolve(&self, name: &[u8]) -> Option<(ActionId, Option<SchemaVersion>)> {
        if let Some(i) = self
            .actions
            .iter()
            .position(|e| e.spec.name.as_bytes() == name)
        {
            return Some((ActionId(i as u16), None));
        }
        self.aliases
            .iter()
            .find(|(a, _, _)| a.as_bytes() == name)
            .map(|(_, id, since)| (*id, Some(*since)))
    }

    pub fn event(&self, name: &[u8]) -> Option<EventId> {
        self.events
            .iter()
            .position(|e| e.as_bytes() == name)
            .map(|i| EventId(i as u16))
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
        use alloc::borrow::ToOwned;
        BehaviorCatalog {
            schema: self.version,
            actions: self
                .actions
                .iter()
                .map(|e| CatalogAction {
                    name: e.spec.name.to_owned(),
                    params: e
                        .spec
                        .params
                        .iter()
                        .map(|param| CatalogParam {
                            name: param.name.to_owned(),
                            kind: match param.kind {
                                ParamKind::Int { min, max } => CatalogKind::Int { min, max },
                                ParamKind::Float { min, max } => CatalogKind::Float { min, max },
                                ParamKind::Bool => CatalogKind::Bool,
                                ParamKind::Enum(names) => CatalogKind::Enum(
                                    names.iter().map(|n| (*n).to_owned()).collect(),
                                ),
                                ParamKind::EntityRef => CatalogKind::EntityRef,
                                ParamKind::Str { max_len } => CatalogKind::Str { max_len },
                                ParamKind::Vec3 => CatalogKind::Vec3,
                            },
                            default: param.default.map(|d| match d {
                                ParamDefault::Int(v) => CatalogDefault::Int(v),
                                ParamDefault::Float(v) => CatalogDefault::Float(v),
                                ParamDefault::Bool(v) => CatalogDefault::Bool(v),
                                ParamDefault::Enum(v) => CatalogDefault::Enum(v),
                                ParamDefault::Str(v) => CatalogDefault::Str(v.to_owned()),
                                ParamDefault::Vec3(v) => CatalogDefault::Vec3(v),
                                ParamDefault::NoEntity => CatalogDefault::NoEntity,
                            }),
                        })
                        .collect(),
                    blocking: e.spec.blocking,
                    doc: e.spec.doc.to_owned(),
                })
                .collect(),
            aliases: self
                .aliases
                .iter()
                .map(|(name, id, since)| CatalogAlias {
                    name: (*name).to_owned(),
                    target: self.actions[id.0 as usize].spec.name.to_owned(),
                    since: *since,
                })
                .collect(),
            events: self.events.iter().map(|e| (*e).to_owned()).collect(),
        }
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
