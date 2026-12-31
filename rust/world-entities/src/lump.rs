//! The entity lump: `{ "key" "value" ... }` blocks, walked in place.
//!
//! # Borrowing
//!
//! Nothing is copied. [`parse_entity_lump`] borrows the lump bytes
//! (`contracts::World::map_entities()` returns them for the map's
//! lifetime), every [`EntityRecord`] borrows its block, and every key and
//! [`FieldValue`] borrows its token. A record keeps only its block's
//! span, so it is `Copy` and allocation-free: [`EntityRecord::pairs`]
//! re-tokenizes the block, which the walk already proved well formed.
//! A game that needs a value past the map's lifetime copies it out.
//!
//! # Stock tokenizer rules (C is the spec: `COM_ParseExt` with line
//! breaks allowed, the `#else` branch of `engine/code/qcommon/q_shared.c`,
//! as `G_GET_ENTITY_TOKEN` in `engine/code/server/sv_game.c` drives it,
//! and `G_ParseSpawnVars` in `engine/code/game/g_spawn.c`)
//!
//! - The lump ends at its first NUL byte or at its end, whichever comes
//!   first (the stock lump is a C string).
//! - Whitespace is every byte `<= b' '` compared as a signed char, as
//!   the reference build (emcc, signed `char`) compares it: bytes
//!   `0x80..=0xFF` are whitespace outside quotes and end an unquoted
//!   word. Inside quotes every byte but `"` and the end is kept.
//! - `//` comments run to the end of the line; `/* */` comments to the
//!   closing `*/` or the end. Both are skipped between tokens.
//! - A quoted token runs from after `"` to the next `"` or the end of
//!   the lump; no escapes. An unquoted word runs to the next
//!   whitespace byte; `{`, `}` and `"` do not split a word.
//! - Every token keeps at most its first 1023 bytes (`MAX_TOKEN_CHARS
//!   - 1`); the rest is consumed and dropped.
//! - The opening token of an entity counts as a brace when its first
//!   byte is `{` (so `{abc` opens an entity, and so does a quoted
//!   `"{"`). A key whose first byte is `}` closes the entity, quoted or
//!   not. A value whose first byte is `}` is a fault (stock "closing
//!   brace without data"). The walk ends cleanly when no token is left
//!   (stock: empty token and no parse point). An empty quoted token
//!   `""` is a token: as a key or value it is the empty string, as an
//!   opening token it is a fault.
//! - Keys compare ASCII case-insensitively (`Q_stricmp`). Duplicate keys
//!   are kept in order: [`EntityRecord::get`] answers the first
//!   (`G_SpawnString` semantics), [`EntityRecord::get_last`] the last
//!   (the stock field table, `G_ParseField`, applies every pair in order
//!   so the last one wins).
//!
//! # Faults
//!
//! Every input is accepted without panicking. A malformed lump yields
//! one `Err(LumpFault)` at the first fault and then ends (the iterator
//! is fused); records before it were valid and stay usable. Stock calls
//! `G_Error` at the same points, ending the map load; the game decides
//! whether a fault is fatal. Capacity faults exist only under
//! [`LumpLimits::STOCK`]; [`parse_entity_lump`] uses
//! [`LumpLimits::NONE`].

use crate::field::FieldValue;

/// The stock token length cap, in bytes (`MAX_TOKEN_CHARS - 1`).
pub const MAX_TOKEN_BYTES: usize = 1023;

/// Per-entity capacity checks. Stock limits are capacity artifacts of
/// fixed arrays (`MAX_SPAWN_VARS`, `MAX_SPAWN_VARS_CHARS` in
/// `g_local.h`), so they are opt-in for a game that must reject exactly
/// the maps the stock game rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LumpLimits {
    /// Most key/value pairs in one entity; `None` is unbounded.
    pub max_pairs: Option<usize>,
    /// Most bytes of key and value text in one entity, each token
    /// counted as its (capped) length plus one terminator, the stock
    /// `G_AddSpawnVarToken` accounting; `None` is unbounded.
    pub max_chars: Option<usize>,
}

impl LumpLimits {
    /// No capacity checks.
    pub const NONE: LumpLimits = LumpLimits {
        max_pairs: None,
        max_chars: None,
    };
    /// The stock limits: 64 pairs and 4096 characters per entity.
    pub const STOCK: LumpLimits = LumpLimits {
        max_pairs: Some(64),
        max_chars: Some(4096),
    };
}

/// Why the walk stopped early. `offset` is the byte offset into the lump
/// of the token (or, for capacity faults, the entity's opening token)
/// where the fault was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LumpFault {
    /// An entity's opening token does not start with `{`.
    ExpectedOpenBrace { offset: usize },
    /// The lump ended inside an entity, before a key or a value.
    UnterminatedEntity { offset: usize },
    /// A value token starts with `}`.
    MissingValue { offset: usize },
    /// More pairs than [`LumpLimits::max_pairs`].
    TooManyPairs { offset: usize },
    /// More text than [`LumpLimits::max_chars`].
    TooManyChars { offset: usize },
}

/// One entity block, borrowed from the lump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityRecord<'a> {
    /// The lump bytes from just after the opening token through the
    /// closing key token, inclusive.
    body: &'a [u8],
    /// Byte offset of the opening token in the lump.
    offset: usize,
    /// Position of this record in the lump, from 0.
    index: usize,
    /// Number of key/value pairs.
    pairs: usize,
}

impl<'a> EntityRecord<'a> {
    /// Position of this entity in the lump, from 0 (worldspawn is 0 in
    /// a stock map). Not an entity number: the game numbers what it
    /// spawns.
    pub fn index(&self) -> usize {
        self.index
    }

    /// Byte offset of the entity's opening token in the lump, for
    /// diagnostics.
    pub fn byte_offset(&self) -> usize {
        self.offset
    }

    /// Number of key/value pairs, duplicates included.
    pub fn len(&self) -> usize {
        self.pairs
    }

    /// True when the entity has no pairs (`{ }`).
    pub fn is_empty(&self) -> bool {
        self.pairs == 0
    }

    /// Every pair in lump order, duplicates included.
    pub fn pairs(&self) -> Pairs<'a> {
        todo!("fill: tokenizer over self.body, yielding (key, value) until the closing key")
    }

    /// The first value whose key equals `key` ASCII case-insensitively.
    pub fn get(&self, key: &str) -> Option<FieldValue<'a>> {
        let _ = key;
        todo!("fill: first match over pairs(), Q_stricmp semantics")
    }

    /// The last value whose key equals `key` ASCII case-insensitively.
    pub fn get_last(&self, key: &str) -> Option<FieldValue<'a>> {
        let _ = key;
        todo!("fill: last match over pairs()")
    }
}

/// The pairs of one [`EntityRecord`], in lump order.
#[derive(Clone, Debug)]
pub struct Pairs<'a> {
    body: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Pairs<'a> {
    type Item = (&'a [u8], FieldValue<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let _ = (self.body, self.pos);
        todo!("fill: key token; a key starting with a closing brace ends; value token")
    }
}

/// Walks an entity lump. Yields each entity as `Ok`, or one `Err` at
/// the first fault, then `None` forever.
#[derive(Clone, Debug)]
pub struct EntityLump<'a> {
    lump: &'a [u8],
    pos: usize,
    next_index: usize,
    limits: LumpLimits,
    done: bool,
}

impl<'a> Iterator for EntityLump<'a> {
    type Item = Result<EntityRecord<'a>, LumpFault>;

    fn next(&mut self) -> Option<Self::Item> {
        let _ = (self.lump, self.pos, self.next_index, self.limits, self.done);
        todo!(
            "fill: G_ParseSpawnVars over the stock tokenizer; no token -> None; \
             fault -> Some(Err) then fused"
        )
    }
}

impl core::iter::FusedIterator for EntityLump<'_> {}

/// Walks `lump` with no capacity limits.
pub fn parse_entity_lump(lump: &[u8]) -> EntityLump<'_> {
    parse_entity_lump_with(lump, LumpLimits::NONE)
}

/// Walks `lump` with the given capacity limits.
pub fn parse_entity_lump_with(lump: &[u8], limits: LumpLimits) -> EntityLump<'_> {
    EntityLump {
        lump,
        pos: 0,
        next_index: 0,
        limits,
        done: false,
    }
}
