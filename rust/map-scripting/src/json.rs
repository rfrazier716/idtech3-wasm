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
use alloc::collections::BTreeSet;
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
        if !self.raw.contains(&b'\\') {
            return match core::str::from_utf8(self.raw) {
                Ok(text) => Cow::Borrowed(text),
                // Only reachable for a hand-built token: `parse`
                // rejects invalid UTF-8. Stay total anyway.
                Err(_) => Cow::Owned(alloc::string::String::from_utf8_lossy(self.raw).into_owned()),
            };
        }
        let raw = alloc::string::String::from_utf8_lossy(self.raw);
        Cow::Owned(decode_escapes(&raw))
    }

    /// True when the decoded text equals `s` (no allocation when the
    /// raw bytes hold no escape).
    pub fn is(&self, s: &str) -> bool {
        if self.raw.contains(&b'\\') {
            self.text() == s
        } else {
            self.raw == s.as_bytes()
        }
    }
}

/// Decodes validated escapes. Total on hand-built input: an invalid
/// escape keeps the escaped character, a bad `\\u` keeps a replacement
/// character; `parse` never lets either reach here.
fn decode_escapes(raw: &str) -> alloc::string::String {
    let mut out = alloc::string::String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('/') => out.push('/'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let first = take_hex4(&mut chars);
                match first {
                    Some(unit @ 0xD800..=0xDBFF) => {
                        // A high surrogate: consume a following
                        // `\\uXXXX` low surrogate if present.
                        let mut lookahead = chars.clone();
                        let paired =
                            if lookahead.next() == Some('\\') && lookahead.next() == Some('u') {
                                take_hex4(&mut lookahead)
                            } else {
                                None
                            };
                        match paired {
                            Some(low @ 0xDC00..=0xDFFF) => {
                                chars = lookahead;
                                let code = 0x10000
                                    + (((unit - 0xD800) as u32) << 10)
                                    + (low - 0xDC00) as u32;
                                out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                            }
                            _ => out.push('\u{fffd}'),
                        }
                    }
                    Some(unit) => {
                        out.push(char::from_u32(unit as u32).unwrap_or('\u{fffd}'));
                    }
                    None => out.push('\u{fffd}'),
                }
            }
            Some(other) => out.push(other),
        }
    }
    out
}

fn take_hex4(chars: &mut core::str::Chars<'_>) -> Option<u16> {
    let mut value: u16 = 0;
    for _ in 0..4 {
        value = value
            .checked_mul(16)?
            .checked_add(chars.next()?.to_digit(16)? as u16)?;
    }
    Some(value)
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
        match &self.value {
            JsonValue::Object(members) => members.iter().find(|(k, _)| k.is(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    /// An integral number in `i32` range (`2`, `-7`; `2.0` and `1e3`
    /// are not integers here).
    pub fn as_i32(&self) -> Option<i32> {
        let JsonValue::Number(text) = self.value else {
            return None;
        };
        if text.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
            return None;
        }
        text.parse::<i64>().ok().and_then(|v| i32::try_from(v).ok())
    }

    /// A number as the nearest `f32`; `None` when it overflows to
    /// infinity.
    pub fn as_f32(&self) -> Option<f32> {
        let JsonValue::Number(text) = self.value else {
            return None;
        };
        text.parse::<f32>().ok().filter(|v| v.is_finite())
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

fn err(offset: usize, kind: JsonErrorKind) -> JsonError {
    JsonError { offset, kind }
}

/// A container under construction on the explicit stack, so nesting
/// depth is bounded by `max_depth` and by heap, never by the call
/// stack, whatever limits the caller passes.
enum Frame<'a> {
    Array {
        offset: usize,
        items: Vec<Json<'a>>,
    },
    Object {
        offset: usize,
        items: Vec<(JsonStr<'a>, Json<'a>)>,
        key: Option<JsonStr<'a>>,
        /// Decoded keys seen so far, for the duplicate check: a set
        /// keeps a hostile many-key object at O(n log n) instead of
        /// comparing each key against every earlier one.
        seen: BTreeSet<Cow<'a, str>>,
    },
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
    limits: JsonLimits,
    values: u32,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.input.len()
            && matches!(self.input[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn count_value(&mut self, offset: usize) -> Result<(), JsonError> {
        self.values = self.values.saturating_add(1);
        if self.values > self.limits.max_values {
            return Err(err(offset, JsonErrorKind::TooManyValues));
        }
        Ok(())
    }

    fn literal(&mut self, word: &[u8]) -> Result<(), JsonError> {
        for (i, want) in word.iter().enumerate() {
            match self.input.get(self.pos + i) {
                None => return Err(err(self.input.len(), JsonErrorKind::UnexpectedEnd)),
                Some(got) if got == want => {}
                Some(_) => return Err(err(self.pos + i, JsonErrorKind::UnexpectedByte)),
            }
        }
        self.pos += word.len();
        Ok(())
    }

    fn hex4(&mut self, at: usize) -> Result<u16, JsonError> {
        // `at` is the offset of the first hex digit.
        let mut value: u16 = 0;
        for i in 0..4 {
            match self.input.get(at + i) {
                None => return Err(err(self.input.len(), JsonErrorKind::UnexpectedEnd)),
                Some(b) => match (*b as char).to_digit(16) {
                    Some(d) => value = value * 16 + d as u16,
                    None => return Err(err(at + i, JsonErrorKind::BadEscape)),
                },
            }
        }
        Ok(value)
    }

    /// Length of the UTF-8 sequence starting at `at`, or `None` when
    /// the bytes there are not one valid scalar (overlong forms,
    /// surrogate range, past U+10FFFF, truncated).
    fn utf8_len(&self, at: usize) -> Option<usize> {
        let b = |i: usize| self.input.get(at + i).copied();
        let cont = |i: usize| matches!(b(i), Some(0x80..=0xBF));
        match b(0)? {
            0x00..=0x7F => Some(1),
            0xC2..=0xDF if cont(1) => Some(2),
            0xE0 if matches!(b(1), Some(0xA0..=0xBF)) && cont(2) => Some(3),
            0xE1..=0xEC if cont(1) && cont(2) => Some(3),
            0xED if matches!(b(1), Some(0x80..=0x9F)) && cont(2) => Some(3),
            0xEE..=0xEF if cont(1) && cont(2) => Some(3),
            0xF0 if matches!(b(1), Some(0x90..=0xBF)) && cont(2) && cont(3) => Some(4),
            0xF1..=0xF3 if cont(1) && cont(2) && cont(3) => Some(4),
            0xF4 if matches!(b(1), Some(0x80..=0x8F)) && cont(2) && cont(3) => Some(4),
            _ => None,
        }
    }

    /// A string token; `self.pos` is at the opening quote.
    fn string(&mut self) -> Result<JsonStr<'a>, JsonError> {
        let start = self.pos;
        let mut i = start + 1;
        loop {
            let Some(byte) = self.input.get(i).copied() else {
                return Err(err(self.input.len(), JsonErrorKind::UnexpectedEnd));
            };
            match byte {
                b'"' => {
                    self.pos = i + 1;
                    return Ok(JsonStr {
                        raw: &self.input[start + 1..i],
                        offset: start,
                    });
                }
                b'\\' => {
                    let Some(esc) = self.input.get(i + 1).copied() else {
                        return Err(err(self.input.len(), JsonErrorKind::UnexpectedEnd));
                    };
                    match esc {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => i += 2,
                        b'u' => {
                            let unit = self.hex4(i + 2)?;
                            if (0xD800..=0xDBFF).contains(&unit) {
                                // Must be followed by a low surrogate.
                                if self.input.get(i + 6) != Some(&b'\\')
                                    || self.input.get(i + 7) != Some(&b'u')
                                {
                                    return Err(err(i, JsonErrorKind::BadEscape));
                                }
                                let low = self.hex4(i + 8)?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(err(i, JsonErrorKind::BadEscape));
                                }
                                i += 12;
                            } else if (0xDC00..=0xDFFF).contains(&unit) {
                                return Err(err(i, JsonErrorKind::BadEscape));
                            } else {
                                i += 6;
                            }
                        }
                        _ => return Err(err(i + 1, JsonErrorKind::BadEscape)),
                    }
                }
                0x00..=0x1F => return Err(err(i, JsonErrorKind::UnexpectedByte)),
                _ => match self.utf8_len(i) {
                    Some(len) => i += len,
                    None => return Err(err(i, JsonErrorKind::BadUtf8)),
                },
            }
        }
    }

    fn number(&mut self) -> Result<Json<'a>, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(err(self.pos, JsonErrorKind::BadNumber));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(err(self.pos, JsonErrorKind::BadNumber)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(err(self.pos, JsonErrorKind::BadNumber));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(err(self.pos, JsonErrorKind::BadNumber));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        // Grammar-checked ASCII, so this conversion cannot fail; stay
        // total if it somehow did.
        let text = core::str::from_utf8(&self.input[start..self.pos]).unwrap_or("0");
        Ok(Json {
            offset: start,
            value: JsonValue::Number(text),
        })
    }

    fn scalar(&mut self) -> Result<Json<'a>, JsonError> {
        let offset = self.pos;
        let value = match self.peek() {
            Some(b'"') => JsonValue::String(self.string()?),
            Some(b't') => {
                self.literal(b"true")?;
                JsonValue::Bool(true)
            }
            Some(b'f') => {
                self.literal(b"false")?;
                JsonValue::Bool(false)
            }
            Some(b'n') => {
                self.literal(b"null")?;
                JsonValue::Null
            }
            Some(b'-' | b'0'..=b'9') => return self.number(),
            Some(_) => return Err(err(offset, JsonErrorKind::UnexpectedByte)),
            None => return Err(err(offset, JsonErrorKind::UnexpectedEnd)),
        };
        Ok(Json { offset, value })
    }

    /// An object key and its colon; stores the key in the top frame.
    fn object_key(&mut self, stack: &mut [Frame<'a>]) -> Result<(), JsonError> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => {}
            Some(_) => return Err(err(self.pos, JsonErrorKind::UnexpectedByte)),
            None => return Err(err(self.pos, JsonErrorKind::UnexpectedEnd)),
        }
        let key = self.string()?;
        if let Some(Frame::Object {
            key: slot, seen, ..
        }) = stack.last_mut()
        {
            if !seen.insert(key.text()) {
                return Err(err(key.offset, JsonErrorKind::DuplicateKey));
            }
            *slot = Some(key);
        }
        self.skip_ws();
        match self.peek() {
            Some(b':') => {
                self.pos += 1;
                Ok(())
            }
            Some(_) => Err(err(self.pos, JsonErrorKind::UnexpectedByte)),
            None => Err(err(self.pos, JsonErrorKind::UnexpectedEnd)),
        }
    }
}

/// Reads one JSON document under `limits`.
pub fn parse(input: &[u8], limits: JsonLimits) -> Result<Json<'_>, JsonError> {
    if input.len() > limits.max_bytes {
        return Err(err(limits.max_bytes, JsonErrorKind::TooLong));
    }
    let mut parser = Parser {
        input,
        pos: 0,
        limits,
        values: 0,
    };
    let mut stack: Vec<Frame<'_>> = Vec::new();
    let top = 'outer: loop {
        parser.skip_ws();
        let offset = parser.pos;
        let mut completed = match parser.peek() {
            Some(open @ (b'[' | b'{')) => {
                if stack.len() + 1 > limits.max_depth as usize {
                    return Err(err(offset, JsonErrorKind::TooDeep));
                }
                parser.count_value(offset)?;
                parser.pos += 1;
                parser.skip_ws();
                let close = if open == b'[' { b']' } else { b'}' };
                if parser.peek() == Some(close) {
                    parser.pos += 1;
                    Json {
                        offset,
                        value: if open == b'[' {
                            JsonValue::Array(Vec::new())
                        } else {
                            JsonValue::Object(Vec::new())
                        },
                    }
                } else {
                    stack.push(if open == b'[' {
                        Frame::Array {
                            offset,
                            items: Vec::new(),
                        }
                    } else {
                        Frame::Object {
                            offset,
                            items: Vec::new(),
                            key: None,
                            seen: BTreeSet::new(),
                        }
                    });
                    if open == b'{' {
                        parser.object_key(&mut stack)?;
                    }
                    continue 'outer;
                }
            }
            Some(_) => {
                parser.count_value(offset)?;
                parser.scalar()?
            }
            None => return Err(err(offset, JsonErrorKind::UnexpectedEnd)),
        };
        // Deliver the completed value to its parent, closing
        // containers as their brackets arrive.
        loop {
            let Some(frame) = stack.last_mut() else {
                break 'outer completed;
            };
            match frame {
                Frame::Array { items, .. } => items.push(completed),
                Frame::Object { items, key, .. } => {
                    // The key was stored before the value was read.
                    if let Some(key) = key.take() {
                        items.push((key, completed));
                    }
                }
            }
            parser.skip_ws();
            match parser.peek() {
                Some(b',') => {
                    parser.pos += 1;
                    if matches!(stack.last(), Some(Frame::Object { .. })) {
                        parser.object_key(&mut stack)?;
                    }
                    continue 'outer;
                }
                Some(close @ (b']' | b'}')) => {
                    let matches_frame = matches!(
                        (close, stack.last()),
                        (b']', Some(Frame::Array { .. })) | (b'}', Some(Frame::Object { .. }))
                    );
                    if !matches_frame {
                        return Err(err(parser.pos, JsonErrorKind::UnexpectedByte));
                    }
                    parser.pos += 1;
                    completed = match stack.pop() {
                        Some(Frame::Array { offset, items }) => Json {
                            offset,
                            value: JsonValue::Array(items),
                        },
                        Some(Frame::Object { offset, items, .. }) => Json {
                            offset,
                            value: JsonValue::Object(items),
                        },
                        None => return Err(err(parser.pos, JsonErrorKind::UnexpectedByte)),
                    };
                }
                Some(_) => return Err(err(parser.pos, JsonErrorKind::UnexpectedByte)),
                None => return Err(err(parser.pos, JsonErrorKind::UnexpectedEnd)),
            }
        }
    };
    parser.skip_ws();
    if parser.pos < input.len() {
        return Err(err(parser.pos, JsonErrorKind::TrailingData));
    }
    Ok(top)
}
