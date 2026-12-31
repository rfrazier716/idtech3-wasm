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
        todo!("fill: transcribe bg_lib atoi; skip <= ' ' (signed), sign, digits, wrapping")
    }

    /// bg_lib `atof`, all f32.
    pub fn f32_stock(&self) -> f32 {
        todo!(
            "fill: transcribe bg_lib atof in f32: value*10+c, then value += c*fraction, \
             fraction *= 0.1, result value*sign"
        )
    }

    /// bg_lib `sscanf(value, "%f %f %f")`: three successive `_atof`
    /// reads, missing components 0.
    pub fn vec3_stock(&self) -> Vec3 {
        todo!("fill: three _atof reads in sequence, exactly as bg_lib consumes the string")
    }

    /// `spawnflags` as stock reads it (`atoi`), as bits.
    pub fn spawnflags_stock(&self) -> u32 {
        self.i32_stock() as u32
    }

    /// A clean decimal `i32`.
    pub fn i32_strict(&self) -> Result<i32, FieldError> {
        todo!("fill: trim ASCII whitespace, sign, digits only, checked range")
    }

    /// A clean, finite decimal float (fraction and exponent allowed),
    /// correctly rounded to f32 by `core`'s `str::parse`.
    pub fn f32_strict(&self) -> Result<f32, FieldError> {
        todo!("fill: grammar check, then core str::parse::<f32>, reject non-finite")
    }

    /// Exactly three clean floats separated by ASCII whitespace.
    pub fn vec3_strict(&self) -> Result<Vec3, FieldError> {
        todo!("fill: split on ASCII whitespace, three f32_strict components")
    }
}

/// The stock entity angles from a record's pairs, applied in lump
/// order as the stock field table does: `"angles"` sets all three
/// (`vec3_stock`), `"angle"` sets `[0, v, 0]` (`f32_stock`), and the
/// last of either wins. `[0, 0, 0]` when neither is present.
pub fn angles_stock(record: &crate::EntityRecord<'_>) -> Vec3 {
    let _ = record;
    todo!("fill: fold pairs(); F_VECTOR for angles, F_ANGLEHACK for angle")
}

/// The stock `G_SetMovedir`: angles exactly `[0, -1, 0]` mean straight
/// up (`[0, 0, 1]`), exactly `[0, -2, 0]` straight down (`[0, 0, -1]`)
/// (exact float comparison, as `VectorCompare`), and anything else is
/// the forward row of [`deterministic_math::angles_to_axis`]. The stock
/// function also clears the entity's angles; that write is the game's.
pub fn movedir_from_angles(angles: Vec3) -> Vec3 {
    let _ = angles;
    todo!("fill: the two special cases, else angles_to_axis(angles)[0]")
}
