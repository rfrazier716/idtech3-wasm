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

use alloc::string::String;
use alloc::vec::Vec;

use crate::json::JsonError;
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

impl BehaviorCatalog {
    /// Canonical JSON, see the module docs.
    pub fn to_json(&self) -> String {
        todo!("fill 8a: canonical writer, escapes per RFC 8259")
    }

    /// Reads a catalog written by any writer of [`CATALOG_FORMAT`].
    pub fn from_json(bytes: &[u8]) -> Result<BehaviorCatalog, CatalogError> {
        let _ = bytes;
        todo!("fill 8a: json::parse then shape-check with offsets")
    }
}
