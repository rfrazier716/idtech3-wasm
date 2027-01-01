//! A bounded JSON reader for the companion file and the catalog.
//!
//! RFC 8259 JSON, read in place: strings and numbers borrow the input
//! and every value carries the byte offset it starts at, so a load
//! diagnostic can point at the exact spot in `maps/<map>.script.json`.
//! Written here rather than taken from a crate because a reader this
//! small is tedious, not hard (rust/DEPENDENCIES.md, "Accepting a
//! crate").
//!
//! Strictness: one top-level value, no trailing commas, no comments,
//! no leading zeros, no NaN or infinities, string escapes as RFC 8259
//! (`\uXXXX` with surrogate pairs), invalid UTF-8 rejected, duplicate
//! object keys rejected (the reader answers "which value" only one
//! way: there is one). Nesting depth and total value count are capped
//! by [`JsonLimits`], so hostile input costs bounded time and memory
//! and never recurses without limit. Every input is accepted without
//! panicking.

use alloc::borrow::Cow;
use alloc::vec::Vec;

/// Reader caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonLimits {
    /// Deepest array/object nesting.
    pub max_depth: u16,
    /// Most values in the document, containers included.
    pub max_values: u32,
    /// Longest input accepted, in bytes.
    pub max_bytes: usize,
}

impl JsonLimits {
    /// 32 levels, 65,536 values, 4 MiB.
    pub const DEFAULT: JsonLimits = JsonLimits {
        max_depth: 32,
        max_values: 65_536,
        max_bytes: 4 << 20,
    };
}

/// Where and why the reader stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonError {
    /// Byte offset into the input.
    pub offset: usize,
    pub kind: JsonErrorKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonErrorKind {
    UnexpectedByte,
    UnexpectedEnd,
    BadEscape,
    BadUtf8,
    BadNumber,
    DuplicateKey,
    TrailingData,
    TooDeep,
    TooManyValues,
    TooLong,
}

/// A string token, borrowed with its escapes still in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonStr<'a> {
    /// The bytes between the quotes.
    pub raw: &'a [u8],
    /// Offset of the opening quote.
    pub offset: usize,
}

impl<'a> JsonStr<'a> {
    /// The decoded text; borrows when there are no escapes.
    pub fn text(&self) -> Cow<'a, str> {
        todo!("fill 8a: decode escapes (already validated by parse)")
    }

    /// True when the decoded text equals `s` (no allocation when the
    /// raw bytes hold no escape).
    pub fn is(&self, s: &str) -> bool {
        let _ = s;
        todo!("fill 8a")
    }
}

/// One value and where it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Json<'a> {
    pub offset: usize,
    pub value: JsonValue<'a>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue<'a> {
    Null,
    Bool(bool),
    /// The number's text, grammar-checked; convert with
    /// [`Json::as_i32`] or [`Json::as_f32`].
    Number(&'a str),
    String(JsonStr<'a>),
    Array(Vec<Json<'a>>),
    /// In document order.
    Object(Vec<(JsonStr<'a>, Json<'a>)>),
}

impl<'a> Json<'a> {
    /// The member `key` of an object, `None` when absent or not an
    /// object.
    pub fn get(&self, key: &str) -> Option<&Json<'a>> {
        let _ = key;
        todo!("fill 8a")
    }

    /// An integral number in `i32` range (`2`, `-7`; `2.0` and `1e3`
    /// are not integers here).
    pub fn as_i32(&self) -> Option<i32> {
        todo!("fill 8a")
    }

    /// A number as the nearest `f32`; `None` when it overflows to
    /// infinity.
    pub fn as_f32(&self) -> Option<f32> {
        todo!("fill 8a: core str::parse::<f32>, reject non-finite")
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.value {
            JsonValue::Bool(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<JsonStr<'a>> {
        match self.value {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json<'a>]> {
        match &self.value {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }
}

/// Reads one JSON document under `limits`.
pub fn parse(input: &[u8], limits: JsonLimits) -> Result<Json<'_>, JsonError> {
    let _ = (input, limits);
    todo!("fill 8a: iterative or depth-capped recursive descent")
}
