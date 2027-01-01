//! The serializable behavior catalog.
//!
//! [`BehaviorCatalog`] is the registry as pure data, for authoring
//! tools (Caulk reads it into its pack manifest and validates map
//! behavior against it before baking). It holds no handlers and owns
//! its strings, so a tool can load it without the game's code.
//!
//! # Format
//!
//! One JSON object, UTF-8, written by [`BehaviorCatalog::to_json`] and
//! read by [`BehaviorCatalog::from_json`] (the crate's own bounded
//! reader, [`crate::json`]; no serde):
//!
//! ```json
//! { "format": 1,
//!   "schema": [1, 2],
//!   "actions": [
//!     { "name": "door_toggle", "blocking": true, "doc": "...",
//!       "params": [
//!         { "name": "speed", "kind": "float", "min": 0, "max": 2000,
//!           "default": 100 },
//!         { "name": "mode", "kind": "enum", "names": ["open", "close"] },
//!         { "name": "who", "kind": "entity" },
//!         { "name": "msg", "kind": "str", "max_len": 128 } ] } ],
//!   "aliases": [ { "name": "door_use", "target": "door_toggle",
//!                  "since": [1, 1] } ],
//!   "events": ["trigger", "death"] }
//! ```
//!
//! `format` versions the layout of this document ([`CATALOG_FORMAT`]);
//! `schema` is the game's [`SchemaVersion`]. A reader rejects a
//! `format` it does not know and ignores object keys it does not know
//! (a newer writer may add keys without bumping `format`). Output is
//! canonical: keys in the order above, arrays in id order, floats in
//! the shortest round-trip form, so the same registry always writes
//! the same bytes.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use crate::json::{Json, JsonError, JsonLimits, JsonValue};
use crate::schema::SchemaVersion;

/// The catalog layout version this crate writes and reads.
pub const CATALOG_FORMAT: u32 = 1;

/// A parameter kind as data.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogKind {
    Int { min: i32, max: i32 },
    Float { min: f32, max: f32 },
    Bool,
    Enum(Vec<String>),
    EntityRef,
    Str { max_len: u16 },
    Vec3,
}

/// A default as data (enum defaults by index, as in the registry).
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogDefault {
    Int(i32),
    Float(f32),
    Bool(bool),
    Enum(u16),
    Str(String),
    Vec3([f32; 3]),
    NoEntity,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogParam {
    pub name: String,
    pub kind: CatalogKind,
    pub default: Option<CatalogDefault>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogAction {
    pub name: String,
    pub params: Vec<CatalogParam>,
    pub blocking: bool,
    pub doc: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogAlias {
    pub name: String,
    pub target: String,
    pub since: SchemaVersion,
}

/// The game's vocabulary as data.
#[derive(Clone, Debug, PartialEq)]
pub struct BehaviorCatalog {
    pub schema: SchemaVersion,
    /// In [`crate::ActionId`] order.
    pub actions: Vec<CatalogAction>,
    pub aliases: Vec<CatalogAlias>,
    /// In [`crate::EventId`] order.
    pub events: Vec<String>,
}

/// Why a catalog document did not read.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogError {
    /// Not well-formed JSON, or over the reader's limits.
    Json(JsonError),
    /// `format` missing or not [`CATALOG_FORMAT`].
    UnknownFormat { offset: usize },
    /// A required key is missing or has the wrong JSON type.
    Shape { offset: usize, what: &'static str },
}

fn write_string(out: &mut String, text: &str) {
    use core::fmt::Write as _;
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Shortest round-trip form. A non-finite value cannot come from a
/// registry (registration refuses it); a hand-built catalog holding
/// one writes `0` rather than invalid JSON.
fn write_float(out: &mut String, value: f32) {
    use core::fmt::Write as _;
    if value.is_finite() {
        let _ = write!(out, "{value:?}");
    } else {
        out.push('0');
    }
}

fn shape(offset: usize, what: &'static str) -> CatalogError {
    CatalogError::Shape { offset, what }
}

fn req<'a>(
    object: &'a Json<'a>,
    key: &str,
    what: &'static str,
) -> Result<&'a Json<'a>, CatalogError> {
    object.get(key).ok_or_else(|| shape(object.offset, what))
}

fn as_string(value: &Json<'_>, what: &'static str) -> Result<String, CatalogError> {
    value
        .as_str()
        .map(|s| s.text().into_owned())
        .ok_or_else(|| shape(value.offset, what))
}

fn as_u16(value: &Json<'_>, what: &'static str) -> Result<u16, CatalogError> {
    value
        .as_i32()
        .and_then(|v| u16::try_from(v).ok())
        .ok_or_else(|| shape(value.offset, what))
}

fn version(value: &Json<'_>, what: &'static str) -> Result<SchemaVersion, CatalogError> {
    let pair = value.as_array().ok_or_else(|| shape(value.offset, what))?;
    if pair.len() != 2 {
        return Err(shape(value.offset, what));
    }
    Ok(SchemaVersion::new(
        as_u16(&pair[0], what)?,
        as_u16(&pair[1], what)?,
    ))
}

fn read_default(kind: &CatalogKind, value: &Json<'_>) -> Result<CatalogDefault, CatalogError> {
    let bad = || shape(value.offset, "default");
    let default = match kind {
        CatalogKind::Int { min, max } => {
            let v = value.as_i32().ok_or_else(bad)?;
            if !(*min..=*max).contains(&v) {
                return Err(bad());
            }
            CatalogDefault::Int(v)
        }
        CatalogKind::Float { min, max } => {
            let v = value.as_f32().ok_or_else(bad)?;
            if !(*min..=*max).contains(&v) {
                return Err(bad());
            }
            CatalogDefault::Float(v)
        }
        CatalogKind::Bool => CatalogDefault::Bool(value.as_bool().ok_or_else(bad)?),
        CatalogKind::Enum(names) => {
            let v = as_u16(value, "default")?;
            if v as usize >= names.len() {
                return Err(bad());
            }
            CatalogDefault::Enum(v)
        }
        CatalogKind::EntityRef => {
            if matches!(value.value, JsonValue::Null) {
                CatalogDefault::NoEntity
            } else {
                return Err(bad());
            }
        }
        CatalogKind::Str { max_len } => {
            let v = as_string(value, "default")?;
            if v.len() > *max_len as usize {
                return Err(bad());
            }
            CatalogDefault::Str(v)
        }
        CatalogKind::Vec3 => {
            let parts = value.as_array().ok_or_else(bad)?;
            if parts.len() != 3 {
                return Err(bad());
            }
            let mut v = [0.0f32; 3];
            for (slot, part) in v.iter_mut().zip(parts) {
                *slot = part.as_f32().ok_or_else(bad)?;
            }
            CatalogDefault::Vec3(v)
        }
    };
    Ok(default)
}

fn read_param(value: &Json<'_>) -> Result<CatalogParam, CatalogError> {
    let name = as_string(req(value, "name", "param name")?, "param name")?;
    // The registry's own rule, so a catalog it could never have
    // written is refused rather than handed to a tool as truth.
    if name.is_empty() || name.len() > 64 || !name.is_ascii() {
        return Err(shape(value.offset, "param name"));
    }
    let kind_value = req(value, "kind", "param kind")?;
    let kind_name = kind_value
        .as_str()
        .ok_or_else(|| shape(kind_value.offset, "param kind"))?;
    let kind = if kind_name.is("int") {
        let min = req(value, "min", "param min")?
            .as_i32()
            .ok_or_else(|| shape(value.offset, "param min"))?;
        let max = req(value, "max", "param max")?
            .as_i32()
            .ok_or_else(|| shape(value.offset, "param max"))?;
        if min > max {
            return Err(shape(value.offset, "param bounds"));
        }
        CatalogKind::Int { min, max }
    } else if kind_name.is("float") {
        let min = req(value, "min", "param min")?
            .as_f32()
            .ok_or_else(|| shape(value.offset, "param min"))?;
        let max = req(value, "max", "param max")?
            .as_f32()
            .ok_or_else(|| shape(value.offset, "param max"))?;
        if min > max {
            return Err(shape(value.offset, "param bounds"));
        }
        CatalogKind::Float { min, max }
    } else if kind_name.is("bool") {
        CatalogKind::Bool
    } else if kind_name.is("enum") {
        let names_value = req(value, "names", "enum names")?;
        let names = names_value
            .as_array()
            .ok_or_else(|| shape(names_value.offset, "enum names"))?;
        if names.is_empty() {
            return Err(shape(names_value.offset, "enum names"));
        }
        let names = names
            .iter()
            .map(|n| as_string(n, "enum names"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut seen = BTreeSet::new();
        for name in &names {
            if name.is_empty() || name.len() > 64 || !name.is_ascii() || !seen.insert(name) {
                return Err(shape(names_value.offset, "enum names"));
            }
        }
        CatalogKind::Enum(names)
    } else if kind_name.is("entity") {
        CatalogKind::EntityRef
    } else if kind_name.is("str") {
        let max_len = as_u16(req(value, "max_len", "param max_len")?, "param max_len")?;
        if max_len == 0 {
            return Err(shape(value.offset, "param max_len"));
        }
        CatalogKind::Str { max_len }
    } else if kind_name.is("vec3") {
        CatalogKind::Vec3
    } else {
        return Err(shape(kind_value.offset, "param kind"));
    };
    let default = match value.get("default") {
        Some(d) => Some(read_default(&kind, d)?),
        None => None,
    };
    Ok(CatalogParam {
        name,
        kind,
        default,
    })
}

impl BehaviorCatalog {
    /// Canonical JSON, see the module docs.
    pub fn to_json(&self) -> String {
        use core::fmt::Write as _;
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"format\":{},\"schema\":[{},{}],\"actions\":[",
            CATALOG_FORMAT, self.schema.major, self.schema.minor
        );
        for (i, action) in self.actions.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            write_string(&mut out, &action.name);
            let _ = write!(out, ",\"blocking\":{},\"doc\":", action.blocking);
            write_string(&mut out, &action.doc);
            out.push_str(",\"params\":[");
            for (j, param) in action.params.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push_str("{\"name\":");
                write_string(&mut out, &param.name);
                match &param.kind {
                    CatalogKind::Int { min, max } => {
                        let _ = write!(out, ",\"kind\":\"int\",\"min\":{min},\"max\":{max}");
                    }
                    CatalogKind::Float { min, max } => {
                        out.push_str(",\"kind\":\"float\",\"min\":");
                        write_float(&mut out, *min);
                        out.push_str(",\"max\":");
                        write_float(&mut out, *max);
                    }
                    CatalogKind::Bool => out.push_str(",\"kind\":\"bool\""),
                    CatalogKind::Enum(names) => {
                        out.push_str(",\"kind\":\"enum\",\"names\":[");
                        for (k, name) in names.iter().enumerate() {
                            if k > 0 {
                                out.push(',');
                            }
                            write_string(&mut out, name);
                        }
                        out.push(']');
                    }
                    CatalogKind::EntityRef => out.push_str(",\"kind\":\"entity\""),
                    CatalogKind::Str { max_len } => {
                        let _ = write!(out, ",\"kind\":\"str\",\"max_len\":{max_len}");
                    }
                    CatalogKind::Vec3 => out.push_str(",\"kind\":\"vec3\""),
                }
                if let Some(default) = &param.default {
                    out.push_str(",\"default\":");
                    match default {
                        CatalogDefault::Int(v) => {
                            let _ = write!(out, "{v}");
                        }
                        CatalogDefault::Float(v) => write_float(&mut out, *v),
                        CatalogDefault::Bool(v) => {
                            let _ = write!(out, "{v}");
                        }
                        CatalogDefault::Enum(v) => {
                            let _ = write!(out, "{v}");
                        }
                        CatalogDefault::Str(v) => write_string(&mut out, v),
                        CatalogDefault::Vec3(v) => {
                            out.push('[');
                            for (k, component) in v.iter().enumerate() {
                                if k > 0 {
                                    out.push(',');
                                }
                                write_float(&mut out, *component);
                            }
                            out.push(']');
                        }
                        CatalogDefault::NoEntity => out.push_str("null"),
                    }
                }
                out.push('}');
            }
            out.push_str("]}");
        }
        out.push_str("],\"aliases\":[");
        for (i, alias) in self.aliases.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            write_string(&mut out, &alias.name);
            out.push_str(",\"target\":");
            write_string(&mut out, &alias.target);
            let _ = write!(
                out,
                ",\"since\":[{},{}]}}",
                alias.since.major, alias.since.minor
            );
        }
        out.push_str("],\"events\":[");
        for (i, event) in self.events.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_string(&mut out, event);
        }
        out.push_str("]}");
        out
    }

    /// Reads a catalog written by any writer of [`CATALOG_FORMAT`].
    /// Names are checked against the registry's own rules (the
    /// `[a-z0-9_]` charset, one namespace across actions, aliases and
    /// events, alias targets naming an action, distinct parameter
    /// and enum names), so a catalog no registry could have written
    /// is refused instead of handed to a tool as truth.
    pub fn from_json(bytes: &[u8]) -> Result<BehaviorCatalog, CatalogError> {
        let root = crate::json::parse(bytes, JsonLimits::DEFAULT).map_err(CatalogError::Json)?;
        if !matches!(root.value, JsonValue::Object(_)) {
            return Err(shape(root.offset, "catalog"));
        }
        match root.get("format") {
            Some(format) if format.as_i32() == Some(CATALOG_FORMAT as i32) => {}
            Some(format) => {
                return Err(CatalogError::UnknownFormat {
                    offset: format.offset,
                });
            }
            None => {
                return Err(CatalogError::UnknownFormat {
                    offset: root.offset,
                });
            }
        }
        let schema = version(req(&root, "schema", "schema")?, "schema")?;
        let actions_value = req(&root, "actions", "actions")?;
        let action_values = actions_value
            .as_array()
            .ok_or_else(|| shape(actions_value.offset, "actions"))?;
        // One namespace across actions, aliases and events, as in
        // the registry; a set keeps the check O(n log n) on a
        // hostile many-action catalog.
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut action_names: BTreeSet<String> = BTreeSet::new();
        let mut actions = Vec::new();
        for action in action_values {
            let name = as_string(req(action, "name", "action name")?, "action name")?;
            if !crate::registry::valid_name(&name) || !taken.insert(name.clone()) {
                return Err(shape(action.offset, "action name"));
            }
            action_names.insert(name.clone());
            let blocking = match action.get("blocking") {
                Some(b) => b.as_bool().ok_or_else(|| shape(b.offset, "blocking"))?,
                None => false,
            };
            let doc = match action.get("doc") {
                Some(d) => as_string(d, "doc")?,
                None => String::new(),
            };
            let params = match action.get("params") {
                Some(p) => p
                    .as_array()
                    .ok_or_else(|| shape(p.offset, "params"))?
                    .iter()
                    .map(read_param)
                    .collect::<Result<Vec<_>, _>>()?,
                None => Vec::new(),
            };
            let mut param_names = BTreeSet::new();
            for param in &params {
                if !param_names.insert(&param.name) {
                    return Err(shape(action.offset, "param name"));
                }
            }
            actions.push(CatalogAction {
                name,
                params,
                blocking,
                doc,
            });
        }
        let mut aliases = Vec::new();
        if let Some(values) = root.get("aliases") {
            for alias in values
                .as_array()
                .ok_or_else(|| shape(values.offset, "aliases"))?
            {
                let name = as_string(req(alias, "name", "alias name")?, "alias name")?;
                let target = as_string(req(alias, "target", "alias target")?, "alias target")?;
                if !crate::registry::valid_name(&name)
                    || taken.contains(&name)
                    || !action_names.contains(&target)
                {
                    return Err(shape(alias.offset, "alias name"));
                }
                taken.insert(name.clone());
                aliases.push(CatalogAlias {
                    name,
                    target,
                    since: version(req(alias, "since", "alias since")?, "alias since")?,
                });
            }
        }
        let mut events = Vec::new();
        if let Some(values) = root.get("events") {
            for event in values
                .as_array()
                .ok_or_else(|| shape(values.offset, "events"))?
            {
                let name = as_string(event, "events")?;
                if !crate::registry::valid_name(&name) || !taken.insert(name.clone()) {
                    return Err(shape(event.offset, "events"));
                }
                events.push(name);
            }
        }
        Ok(BehaviorCatalog {
            schema,
            actions,
            aliases,
            events,
        })
    }
}
