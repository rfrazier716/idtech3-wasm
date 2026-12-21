//! The state of the player a snapshot is for.
use core::ops::Range;

use abi::{PlayerState, Word};

use crate::delta::{Coding, Coding::*, Field, Layout, Sent};
use crate::{DecodeError, Reader, Writer};

const fn field(name: &'static core::ffi::CStr, word: u8, coding: Coding) -> Field {
    Field { name, word, coding }
}

/// The single values, in wire order.
#[rustfmt::skip]
pub static FIELDS: [Field; 48] = [
    field(c"commandTime", 0, Unsigned(32)),
    field(c"origin[0]", 5, Float),
    field(c"origin[1]", 6, Float),
    field(c"bobCycle", 2, Unsigned(8)),
    field(c"velocity[0]", 8, Float),
    field(c"velocity[1]", 9, Float),
    field(c"viewangles[1]", 39, Float),
    field(c"viewangles[0]", 38, Float),
    field(c"weaponTime", 11, Signed(16)),
    field(c"origin[2]", 7, Float),
    field(c"velocity[2]", 10, Float),
    field(c"legsTimer", 18, Unsigned(8)),
    field(c"pm_time", 4, Signed(16)),
    field(c"eventSequence", 27, Unsigned(16)),
    field(c"torsoAnim", 21, Unsigned(8)),
    field(c"movementDir", 22, Unsigned(4)),
    field(c"events[0]", 28, Unsigned(8)),
    field(c"legsAnim", 19, Unsigned(8)),
    field(c"events[1]", 29, Unsigned(8)),
    field(c"pm_flags", 3, Unsigned(16)),
    field(c"groundEntityNum", 17, Unsigned(10)),
    field(c"weaponstate", 37, Unsigned(4)),
    field(c"eFlags", 26, Unsigned(16)),
    field(c"externalEvent", 32, Unsigned(10)),
    field(c"gravity", 12, Unsigned(16)),
    field(c"speed", 13, Unsigned(16)),
    field(c"delta_angles[1]", 15, Unsigned(16)),
    field(c"externalEventParm", 33, Unsigned(8)),
    field(c"viewheight", 41, Signed(8)),
    field(c"damageEvent", 42, Unsigned(8)),
    field(c"damageYaw", 43, Unsigned(8)),
    field(c"damagePitch", 44, Unsigned(8)),
    field(c"damageCount", 45, Unsigned(8)),
    field(c"generic1", 110, Unsigned(8)),
    field(c"pm_type", 1, Unsigned(8)),
    field(c"delta_angles[0]", 14, Unsigned(16)),
    field(c"delta_angles[2]", 16, Unsigned(16)),
    field(c"torsoTimer", 20, Unsigned(12)),
    field(c"eventParms[0]", 30, Unsigned(8)),
    field(c"eventParms[1]", 31, Unsigned(8)),
    field(c"clientNum", 35, Unsigned(8)),
    field(c"weapon", 36, Unsigned(5)),
    field(c"viewangles[2]", 40, Float),
    field(c"grapplePoint[0]", 23, Float),
    field(c"grapplePoint[1]", 24, Float),
    field(c"grapplePoint[2]", 25, Float),
    field(c"jumppad_ent", 112, Unsigned(10)),
    field(c"loopSound", 111, Unsigned(16)),
];

static LAYOUT: Layout = Layout {
    fields: &FIELDS,
    zero_flag: false,
};

/// Sixteen numbers the game rules use as they like. A mask says which of them
/// changed.
struct Table {
    words: Range<usize>,
    bits: usize,
}

/// Stats, persistent stats, ammo, and the times at which powerups run out.
static TABLES: [Table; 4] = [
    Table {
        words: 46..62,
        bits: 16,
    },
    Table {
        words: 62..78,
        bits: 16,
    },
    Table {
        words: 94..110,
        bits: 16,
    },
    Table {
        words: 78..94,
        bits: 32,
    },
];

/// Sends `to` to a receiver that has `from`.
pub fn write(out: &mut Writer, from: &PlayerState, to: &PlayerState) {
    LAYOUT.write(out, from, to);
    let masks = TABLES.each_ref().map(|table| {
        let pairs = from[table.words.clone()]
            .iter()
            .zip(&to[table.words.clone()]);
        pairs
            .enumerate()
            .fold(0, |mask, (n, (a, b))| mask | u32::from(a != b) << n)
    });
    let changed = masks != [0; 4];
    out.flag(changed);
    if !changed {
        return;
    }
    for (table, mask) in TABLES.iter().zip(masks) {
        out.flag(mask != 0);
        if mask == 0 {
            continue;
        }
        out.put(mask, 16);
        for (n, value) in to[table.words.clone()].iter().enumerate() {
            if mask >> n & 1 != 0 {
                out.put(value.as_u32(), table.bits);
            }
        }
    }
}

/// What a message contained. Bit `n` of `tables` stands for the n-th of
/// stats, persistent stats, ammo and powerups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub fields: Sent,
    pub tables: u8,
}

/// Brings `state`, which the message builds on, up to date. Table entries
/// missing at the end of a cut-off message become -1.
pub fn read(input: &mut Reader, state: &mut PlayerState) -> Result<Update, DecodeError> {
    let (_, fields) = LAYOUT.read(input, state)?;
    let mut update = Update { fields, tables: 0 };
    if !input.flag() {
        return Ok(update);
    }
    for (bit, table) in TABLES.iter().enumerate() {
        if !input.flag() {
            continue;
        }
        update.tables |= 1 << bit;
        let mask = input.take(16);
        for (n, value) in state[table.words.clone()].iter_mut().enumerate() {
            if mask >> n & 1 != 0 {
                let number = match table.bits {
                    16 => input.short().map(i32::from),
                    _ => input.long(),
                };
                *value = Word::from_i32(number.unwrap_or(-1));
            }
        }
    }
    Ok(update)
}
