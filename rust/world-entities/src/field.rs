//! Typed reads of entity values, and the stock angle-to-direction rule.
//!
//! # Two strictness levels, chosen per read
//!
//! `*_stock` reads transcribe the number parsing the stock game ran on
//! these values. The reference game module is a QVM, so the spec is
//! the QVM C library, `engine/code/game/bg_lib.c` (`atoi`, `atof`,
//! `_atof`, `sscanf`), compiled by q3lcc, whose `double` is 4 bytes:
//! every intermediate is f32, the decimal fraction factor included.
//! They never fail, and they keep the quirks a map may depend on:
//!
//! - Leading bytes `<= b' '` (signed-char compare, so `0x80..=0xFF`
//!   too) are skipped; one `+` or `-` sign is read; digits are read
//!   until the first non-digit and the rest is ignored (`"12abc"` is
//!   12, `"abc"` is 0, `""` is 0).
//! - No exponent, no `inf`, no `nan`, no hex: `"1e3"` is 1.
//! - Integer accumulation wraps on overflow (QVM integer arithmetic).
//! - `atof` accepts a leading `.` (`".5"` is 0.5); `_atof`, which
//!   `sscanf("%f %f %f")` uses for vectors, does not: a component
//!   starting with `.` reads as 0 and consumes nothing past its sign,
//!   so every later component reads the same 0 (`".5 1 2"` is
//!   `[0, 0, 0]`). After a number `_atof` also consumes the one byte
//!   that ended it.
//! - A vector with fewer than three numbers gets 0 for the missing
//!   ones (bg_lib `sscanf` assigns all three).
//!
//! `*_strict` reads accept only a clean number and report anything
//! else: optional surrounding ASCII whitespace, an optional sign,
//! decimal digits, for floats an optional fraction and exponent, a
//! finite in-range result, and for vectors exactly three numbers
//! separated by whitespace. A game picks per key; stock content
//! expects the stock reads.

use crate::Vec3;

/// One value token, borrowed from the lump. Not necessarily UTF-8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldValue<'a>(pub &'a [u8]);

/// Why a strict read rejected a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldError {
    /// No number where one was required (empty, or no digits).
    Empty,
    /// A byte that cannot appear at that position; `at` is its offset
    /// in the value.
    Unexpected { at: usize },
    /// The number does not fit the type, or a float is not finite.
    OutOfRange,
    /// A vector with other than three components; `found` counts them.
    WrongArity { found: usize },
}

impl<'a> FieldValue<'a> {
    /// The raw bytes.
    pub fn as_bytes(&self) -> &'a [u8] {
        self.0
    }

    /// The value as UTF-8, if it is.
    pub fn as_str(&self) -> Option<&'a str> {
        core::str::from_utf8(self.0).ok()
    }

    /// ASCII case-insensitive comparison (`Q_stricmp` semantics), for
    /// classnames and other names.
    pub fn eq_ignore_ascii_case(&self, other: &str) -> bool {
        self.0.eq_ignore_ascii_case(other.as_bytes())
    }

    /// bg_lib `atoi`.
    pub fn i32_stock(&self) -> i32 {
        let mut cur = Cursor { s: self.0, pos: 0 };
        if !cur.skip_stock_whitespace() {
            return 0;
        }
        let sign = cur.stock_sign();
        let mut value: i32 = 0;
        loop {
            let c = cur.next_byte();
            if !c.is_ascii_digit() {
                break;
            }
            value = value.wrapping_mul(10).wrapping_add((c - b'0') as i32);
        }
        value.wrapping_mul(sign)
    }

    /// bg_lib `atof`, all f32.
    pub fn f32_stock(&self) -> f32 {
        let mut cur = Cursor { s: self.0, pos: 0 };
        if !cur.skip_stock_whitespace() {
            return 0.0;
        }
        let sign = cur.stock_sign() as f32;
        let mut value: f32 = 0.0;
        let mut c = cur.peek();
        if c != b'.' {
            loop {
                c = cur.next_byte();
                if !c.is_ascii_digit() {
                    break;
                }
                value = value * 10.0 + (c - b'0') as f32;
            }
        } else {
            cur.pos += 1;
        }
        if c == b'.' {
            let mut fraction: f32 = 0.1;
            loop {
                c = cur.next_byte();
                if !c.is_ascii_digit() {
                    break;
                }
                value += (c - b'0') as f32 * fraction;
                fraction *= 0.1;
            }
        }
        value * sign
    }

    /// bg_lib `sscanf(value, "%f %f %f")`: three successive `_atof`
    /// reads, missing components 0.
    pub fn vec3_stock(&self) -> Vec3 {
        let mut cur = Cursor { s: self.0, pos: 0 };
        [
            underscore_atof(&mut cur),
            underscore_atof(&mut cur),
            underscore_atof(&mut cur),
        ]
    }

    /// `spawnflags` as stock reads it (`atoi`), as bits.
    pub fn spawnflags_stock(&self) -> u32 {
        self.i32_stock() as u32
    }

    /// A clean decimal `i32`.
    pub fn i32_strict(&self) -> Result<i32, FieldError> {
        let (lo, hi) = trim_ascii(self.0);
        parse_i32_strict(&self.0[lo..hi], lo)
    }

    /// A clean, finite decimal float (fraction and exponent allowed),
    /// correctly rounded to f32 by `core`'s `str::parse`.
    pub fn f32_strict(&self) -> Result<f32, FieldError> {
        let (lo, hi) = trim_ascii(self.0);
        parse_f32_strict(&self.0[lo..hi], lo)
    }

    /// Exactly three clean floats separated by ASCII whitespace.
    pub fn vec3_strict(&self) -> Result<Vec3, FieldError> {
        let mut parts: [(usize, usize); 4] = [(0, 0); 4];
        let mut found = 0usize;
        let mut i = 0usize;
        while i < self.0.len() {
            if self.0[i].is_ascii_whitespace() {
                i += 1;
                continue;
            }
            let start = i;
            while i < self.0.len() && !self.0[i].is_ascii_whitespace() {
                i += 1;
            }
            if found < parts.len() {
                parts[found] = (start, i);
            }
            found += 1;
        }
        if found != 3 {
            return Err(FieldError::WrongArity { found });
        }
        Ok([
            parse_f32_strict(&self.0[parts[0].0..parts[0].1], parts[0].0)?,
            parse_f32_strict(&self.0[parts[1].0..parts[1].1], parts[1].0)?,
            parse_f32_strict(&self.0[parts[2].0..parts[2].1], parts[2].0)?,
        ])
    }
}

/// The stock entity angles from a record's pairs, applied in lump
/// order as the stock field table does: `"angles"` sets all three
/// (`vec3_stock`), `"angle"` sets `[0, v, 0]` (`f32_stock`), and the
/// last of either wins. `[0, 0, 0]` when neither is present.
pub fn angles_stock(record: &crate::EntityRecord<'_>) -> Vec3 {
    let mut angles = [0.0; 3];
    for (key, value) in record.pairs() {
        if key.eq_ignore_ascii_case(b"angles") {
            angles = value.vec3_stock();
        } else if key.eq_ignore_ascii_case(b"angle") {
            angles = [0.0, value.f32_stock(), 0.0];
        }
    }
    angles
}

/// The stock `G_SetMovedir`: angles exactly `[0, -1, 0]` mean straight
/// up (`[0, 0, 1]`), exactly `[0, -2, 0]` straight down (`[0, 0, -1]`)
/// (exact float comparison, as `VectorCompare`), and anything else is
/// the forward row of [`deterministic_math::angles_to_axis`]. The stock
/// function also clears the entity's angles; that write is the game's.
pub fn movedir_from_angles(angles: Vec3) -> Vec3 {
    // VectorCompare: exact == per lane, so -0.0 matches 0.0 and NaN
    // matches nothing.
    if angles == [0.0, -1.0, 0.0] {
        [0.0, 0.0, 1.0]
    } else if angles == [0.0, -2.0, 0.0] {
        [0.0, 0.0, -1.0]
    } else {
        deterministic_math::angles_to_axis(angles)[0]
    }
}

/// A read position in a value, for the bg_lib transcriptions. Reading
/// past the end (or at a NUL byte, which ends the C string) yields 0
/// and does not advance, so a later read sees the same end. That is
/// an adaptation, stated plainly: stock `_atof` steps past the NUL
/// whenever a number ends the string, so a vector with fewer than
/// three numbers makes the next `sscanf` read continue into whatever
/// spawn string follows in memory -- usually the next key, which
/// reads as 0, but possibly leftover data from a previous entity.
/// Missing components reading as 0 is the deterministic choice here;
/// the leftover-data case is not reproduced.
struct Cursor<'a> {
    s: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> u8 {
        self.s.get(self.pos).copied().unwrap_or(0)
    }

    /// `c = *string++`, with the end held in place.
    fn next_byte(&mut self) -> u8 {
        let c = self.peek();
        if c != 0 {
            self.pos += 1;
        }
        c
    }

    /// `while (*string <= ' ')`: signed-char compare, so high bytes are
    /// whitespace too. False at the end, where bg_lib returns 0.
    fn skip_stock_whitespace(&mut self) -> bool {
        loop {
            let c = self.peek();
            if c == 0 {
                return false;
            }
            if (c as i8) > b' ' as i8 {
                return true;
            }
            self.pos += 1;
        }
    }

    fn stock_sign(&mut self) -> i32 {
        match self.peek() {
            b'+' => {
                self.pos += 1;
                1
            }
            b'-' => {
                self.pos += 1;
                -1
            }
            _ => 1,
        }
    }
}

/// bg_lib `_atof`, all f32. Unlike `atof` it does not accept a leading
/// `.`: `c` starts as `'0'`, the digit loop is skipped, and the decimal
/// check fails, so it returns 0 having consumed only whitespace and
/// sign. After a number it has consumed the one byte that ended it.
fn underscore_atof(cur: &mut Cursor<'_>) -> f32 {
    if !cur.skip_stock_whitespace() {
        return 0.0;
    }
    let sign = cur.stock_sign() as f32;
    let mut value: f32 = 0.0;
    let mut c: u8 = b'0';
    if cur.peek() != b'.' {
        loop {
            c = cur.next_byte();
            if !c.is_ascii_digit() {
                break;
            }
            value = value * 10.0 + (c - b'0') as f32;
        }
    }
    if c == b'.' {
        let mut fraction: f32 = 0.1;
        loop {
            c = cur.next_byte();
            if !c.is_ascii_digit() {
                break;
            }
            value += (c - b'0') as f32 * fraction;
            fraction *= 0.1;
        }
    }
    value * sign
}

/// The span left after trimming ASCII whitespace from both ends.
fn trim_ascii(s: &[u8]) -> (usize, usize) {
    let mut lo = 0;
    let mut hi = s.len();
    while lo < hi && s[lo].is_ascii_whitespace() {
        lo += 1;
    }
    while hi > lo && s[hi - 1].is_ascii_whitespace() {
        hi -= 1;
    }
    (lo, hi)
}

/// A clean decimal `i32` in `s`, reporting offsets from `base`.
fn parse_i32_strict(s: &[u8], base: usize) -> Result<i32, FieldError> {
    if s.is_empty() {
        return Err(FieldError::Empty);
    }
    let mut i = 0;
    let negative = match s[0] {
        b'+' => {
            i = 1;
            false
        }
        b'-' => {
            i = 1;
            true
        }
        _ => false,
    };
    if i >= s.len() {
        return Err(FieldError::Empty);
    }
    if !s[i].is_ascii_digit() {
        return Err(FieldError::Unexpected { at: base + i });
    }
    let mut value: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        value = value * 10 + (s[i] - b'0') as i64;
        if value > i32::MAX as i64 + 1 {
            return Err(FieldError::OutOfRange);
        }
        i += 1;
    }
    if i < s.len() {
        return Err(FieldError::Unexpected { at: base + i });
    }
    let value = if negative { -value } else { value };
    i32::try_from(value).map_err(|_| FieldError::OutOfRange)
}

/// A clean, finite decimal float in `s`, reporting offsets from `base`:
/// sign, digits with an optional fraction (or a leading `.` with
/// digits), an optional exponent, nothing else.
fn parse_f32_strict(s: &[u8], base: usize) -> Result<f32, FieldError> {
    if s.is_empty() {
        return Err(FieldError::Empty);
    }
    let mut i = 0;
    if s[i] == b'+' || s[i] == b'-' {
        i += 1;
    }
    let mut digits = 0usize;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return Err(if i < s.len() {
            FieldError::Unexpected { at: base + i }
        } else {
            FieldError::Empty
        });
    }
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        i += 1;
        if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return Err(if i < s.len() {
                FieldError::Unexpected { at: base + i }
            } else {
                FieldError::Empty
            });
        }
    }
    if i < s.len() {
        return Err(FieldError::Unexpected { at: base + i });
    }
    // The grammar above is ASCII, so this cannot fail to decode, and
    // core's parser is correctly rounded.
    let text = core::str::from_utf8(s).map_err(|_| FieldError::Unexpected { at: base })?;
    let value: f32 = text.parse().map_err(|_| FieldError::OutOfRange)?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(FieldError::OutOfRange)
    }
}
