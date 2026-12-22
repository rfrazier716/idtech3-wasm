//! Entity states, as sent in every snapshot.
use abi::{DEFAULT_ENTITY_CAPACITY, EntityNum, EntityState, Word};

use crate::delta::{Coding, Coding::*, Field, Layout, Sent};
use crate::{DecodeError, Reader, Writer};

/// Bits of an entity number in the stock protocol.
pub const NUMBER_BITS: usize = DEFAULT_ENTITY_CAPACITY.ilog2() as usize;

const NUMBER: usize = 0;

const fn field(name: &'static core::ffi::CStr, word: u8, coding: Coding) -> Field {
    Field { name, word, coding }
}

/// Everything but the entity's number, in wire order.
#[rustfmt::skip]
pub static FIELDS: [Field; 51] = [
    field(c"pos.trTime", 4, Unsigned(32)),
    field(c"pos.trBase[0]", 6, Float),
    field(c"pos.trBase[1]", 7, Float),
    field(c"pos.trDelta[0]", 9, Float),
    field(c"pos.trDelta[1]", 10, Float),
    field(c"pos.trBase[2]", 8, Float),
    field(c"apos.trBase[1]", 16, Float),
    field(c"pos.trDelta[2]", 11, Float),
    field(c"apos.trBase[0]", 15, Float),
    field(c"event", 45, Unsigned(10)),
    field(c"angles2[1]", 33, Float),
    field(c"eType", 1, Unsigned(8)),
    field(c"torsoAnim", 50, Unsigned(8)),
    field(c"eventParm", 46, Unsigned(8)),
    field(c"legsAnim", 49, Unsigned(8)),
    field(c"groundEntityNum", 37, Unsigned(10)),
    field(c"pos.trType", 3, Unsigned(8)),
    field(c"eFlags", 2, Unsigned(19)),
    field(c"otherEntityNum", 35, Unsigned(10)),
    field(c"weapon", 48, Unsigned(8)),
    field(c"clientNum", 42, Unsigned(8)),
    field(c"angles[1]", 30, Float),
    field(c"pos.trDuration", 5, Unsigned(32)),
    field(c"apos.trType", 12, Unsigned(8)),
    field(c"origin[0]", 23, Float),
    field(c"origin[1]", 24, Float),
    field(c"origin[2]", 25, Float),
    field(c"solid", 44, Unsigned(24)),
    field(c"powerups", 47, Unsigned(16)),
    field(c"modelindex", 40, Unsigned(8)),
    field(c"otherEntityNum2", 36, Unsigned(10)),
    field(c"loopSound", 39, Unsigned(8)),
    field(c"generic1", 51, Unsigned(8)),
    field(c"origin2[2]", 28, Float),
    field(c"origin2[0]", 26, Float),
    field(c"origin2[1]", 27, Float),
    field(c"modelindex2", 41, Unsigned(8)),
    field(c"angles[0]", 29, Float),
    field(c"time", 21, Unsigned(32)),
    field(c"apos.trTime", 13, Unsigned(32)),
    field(c"apos.trDuration", 14, Unsigned(32)),
    field(c"apos.trBase[2]", 17, Float),
    field(c"apos.trDelta[0]", 18, Float),
    field(c"apos.trDelta[1]", 19, Float),
    field(c"apos.trDelta[2]", 20, Float),
    field(c"time2", 22, Unsigned(32)),
    field(c"angles[2]", 31, Float),
    field(c"angles2[0]", 32, Float),
    field(c"angles2[2]", 34, Float),
    field(c"constantLight", 38, Unsigned(32)),
    field(c"frame", 43, Unsigned(16)),
];

static LAYOUT: Layout = Layout {
    fields: &FIELDS,
    zero_flag: true,
};

/// Sends `to` to a receiver that has `from`. If they are equal, nothing is
/// sent unless `always` is set.
pub fn write(
    out: &mut Writer,
    number: EntityNum,
    from: &EntityState,
    to: &EntityState,
    always: bool,
) {
    let changed = LAYOUT.extent(from, to) > 0;
    if !changed && !always {
        return;
    }
    out.put(number.get(), NUMBER_BITS);
    out.flag(false);
    out.flag(changed);
    if changed {
        LAYOUT.write(out, from, to);
    }
}

/// Tells the receiver that the entity is gone.
pub fn send_removal(out: &mut Writer, number: u32) {
    out.put(number, NUMBER_BITS);
    out.flag(true);
}

/// What a message said about an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    Removed,
    Unchanged,
    /// `start` is the reader's position before the first field.
    Changed {
        start: usize,
        sent: Sent,
    },
}

/// Reads what follows an entity's number and brings `state`, which the
/// message builds on, up to date.
pub fn read(
    input: &mut Reader,
    number: EntityNum,
    state: &mut EntityState,
) -> Result<Update, DecodeError> {
    if input.flag() {
        *state = [Word::default(); _];
        state[NUMBER] = Word::from_u32(EntityNum::NONE.get());
        return Ok(Update::Removed);
    }
    let update = if input.flag() {
        let (start, sent) = LAYOUT.read(input, state)?;
        Update::Changed { start, sent }
    } else {
        Update::Unchanged
    };
    state[NUMBER] = Word::from_u32(number.get());
    Ok(update)
}
