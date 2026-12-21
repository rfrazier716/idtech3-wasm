//! Sending a state as its difference from one the receiver has.
//!
//! The fields are in order of how often they change. A count says up to which
//! one something changed; each field up to there has a "changed" bit.
use core::ffi::CStr;

use abi::Word;

use crate::{DecodeError, Reader, Writer};

/// How a field's value is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    /// Small whole numbers take 13 bits, everything else 32.
    Float,
    Unsigned(u8),
    Signed(u8),
}

#[derive(Debug)]
pub struct Field {
    /// For diagnostics.
    pub name: &'static CStr,
    /// Position in the state.
    pub word: u8,
    pub coding: Coding,
}

/// Which fields a message contained. Bit `n` stands for field `n`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// Fields sent with a value. Where zero has its own flag, fields that
    /// became zero are left out.
    pub values: u64,
    /// Floats among them that took 32 bits.
    pub full_floats: u64,
}

pub(crate) struct Layout {
    pub(crate) fields: &'static [Field],
    /// A changed value is preceded by a flag that is clear for zero.
    pub(crate) zero_flag: bool,
}

const SMALL_BITS: usize = 13;
const SMALL_BIAS: i32 = 1 << (SMALL_BITS - 1);

impl Layout {
    /// Fields up to the last one that differs.
    pub(crate) fn extent(&self, from: &[Word], to: &[Word]) -> usize {
        let differs = |f: &Field| from[usize::from(f.word)] != to[usize::from(f.word)];
        self.fields
            .iter()
            .rposition(differs)
            .map_or(0, |last| last + 1)
    }

    /// The count and the fields.
    pub(crate) fn write(&self, out: &mut Writer, from: &[Word], to: &[Word]) {
        let extent = self.extent(from, to);
        out.put(extent as u32, 8);
        for field in &self.fields[..extent] {
            let value = to[usize::from(field.word)];
            let changed = value != from[usize::from(field.word)];
            out.flag(changed);
            if !changed {
                continue;
            }
            if self.zero_flag {
                // -0.0 counts as zero and loses its sign.
                let zero = match field.coding {
                    Coding::Float => value.as_f32() == 0.0,
                    _ => value.as_u32() == 0,
                };
                out.flag(!zero);
                if zero {
                    continue;
                }
            }
            match field.coding {
                Coding::Float => send_float(out, value),
                Coding::Unsigned(bits) | Coding::Signed(bits) => {
                    out.put(value.as_u32(), bits.into());
                }
            }
        }
    }

    /// Reads the count and the fields, and updates `state` with them. Also
    /// returns the position after the count.
    pub(crate) fn read(
        &self,
        input: &mut Reader,
        state: &mut [Word],
    ) -> Result<(usize, Sent), DecodeError> {
        let fields = input
            .byte()
            .and_then(|count| self.fields.get(..count.into()))
            .ok_or(DecodeError::FieldCount)?;
        let start = input.position;
        let mut sent = Sent::default();
        for (n, field) in fields.iter().enumerate() {
            if !input.flag() {
                continue;
            }
            state[usize::from(field.word)] = if self.zero_flag && !input.flag() {
                Word::default()
            } else {
                sent.values |= 1 << n;
                match field.coding {
                    Coding::Float if input.flag() => {
                        sent.full_floats |= 1 << n;
                        Word::from_u32(input.take(32))
                    }
                    Coding::Float => {
                        Word::from_f32((input.take(SMALL_BITS) as i32 - SMALL_BIAS) as f32)
                    }
                    Coding::Unsigned(bits) => Word::from_u32(input.take(bits.into())),
                    Coding::Signed(bits) => Word::from_i32(input.take_signed(bits.into())),
                }
            };
        }
        Ok((start, sent))
    }
}

fn send_float(out: &mut Writer, value: Word) {
    let whole = value.as_f32() as i32;
    let small = whole as f32 == value.as_f32() && (-SMALL_BIAS..SMALL_BIAS).contains(&whole);
    out.flag(!small);
    if small {
        out.put((whole + SMALL_BIAS) as u32, SMALL_BITS);
    } else {
        out.put(value.as_u32(), 32);
    }
}
