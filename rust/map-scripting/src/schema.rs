//! Typed parameter schemas for game-registered actions.
//!
//! A schema is data the game writes at build time: each action names
//! its parameters, their kinds, bounds and defaults. Map data is
//! checked against it once, at load; an action callback only ever
//! sees [`ValidatedParams`] whose values already satisfy the schema,
//! so a callback never parses text or range-checks a number.
//!
//! Parameter kinds are closed: there is no "any" and no raw string
//! that a callback would interpret as code. [`ParamKind::Str`] is an
//! opaque bounded label (a sound path, a print message) the game
//! passes on, never evaluates.

use contracts::Vec3;

/// The semantic version of the game's behavior vocabulary.
///
/// A map states the version it was authored against. It loads when
/// the major versions are equal and the game's minor is at least the
/// map's (minor versions only add actions, parameters with defaults,
/// events and aliases). See [`SchemaVersion::accepts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SchemaVersion {
    pub major: u16,
    pub minor: u16,
}

impl SchemaVersion {
    pub const fn new(major: u16, minor: u16) -> Self {
        SchemaVersion { major, minor }
    }

    /// True when a game at `self` can run a map authored against
    /// `map`: same major, game minor at least the map's.
    pub fn accepts(self, map: SchemaVersion) -> bool {
        self.major == map.major && self.minor >= map.minor
    }
}

/// What a parameter holds. Bounds are inclusive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamKind {
    /// A whole number in `min..=max`.
    Int {
        min: i32,
        max: i32,
    },
    /// A finite number in `min..=max`. NaN and infinities never load.
    Float {
        min: f32,
        max: f32,
    },
    Bool,
    /// One of the listed names; callbacks see the index.
    Enum(&'static [&'static str]),
    /// A `targetname` group, resolved to a dense group id at load.
    /// An unmatched name loads (stock `G_UseTargets` fires nothing for
    /// it) and is reported as a warning.
    EntityRef,
    /// An opaque label of at most `max_len` bytes, copied at load.
    Str {
        max_len: u16,
    },
    /// Three finite numbers.
    Vec3,
}

/// A default used when map data leaves a parameter out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamDefault {
    Int(i32),
    Float(f32),
    Bool(bool),
    /// Index into the enum's names.
    Enum(u16),
    Str(&'static str),
    Vec3(Vec3),
    /// No entity group (an `EntityRef` left out means none).
    NoEntity,
}

/// One named parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamSpec {
    /// ASCII, compared case-sensitively, unique within its action.
    pub name: &'static str,
    pub kind: ParamKind,
    /// `None` makes the parameter required.
    pub default: Option<ParamDefault>,
}

/// One action the game exposes to maps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionSpec {
    /// ASCII `[a-z0-9_]`, unique in the registry (aliases included).
    pub name: &'static str,
    /// In declaration order; [`ValidatedParams`] indexes follow it.
    pub params: &'static [ParamSpec],
    /// A hint for authoring tools that the action usually answers
    /// [`crate::StepOutcome::Pending`] for a while (a mover travel).
    /// The runtime treats every action alike.
    pub blocking: bool,
    /// Human description for the catalog; not interpreted.
    pub doc: &'static str,
}

/// A parameter value after validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamValue {
    Int(i32),
    Float(f32),
    Bool(bool),
    Enum(u16),
    /// A dense `targetname` group id, `None` when left out.
    Entity(Option<crate::GroupId>),
    /// A span in the loaded map's string pool.
    Str(crate::StrId),
    Vec3(Vec3),
}

/// The values a callback receives, in [`ActionSpec::params`] order,
/// every one present (defaults filled) and in range.
#[derive(Clone, Copy, Debug)]
pub struct ValidatedParams<'a> {
    pub(crate) values: &'a [ParamValue],
    pub(crate) strings: &'a crate::program::StringPool,
}

impl<'a> ValidatedParams<'a> {
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<ParamValue> {
        self.values.get(index).copied()
    }

    /// The `Int` at `index`. Panics on a kind mismatch: the schema
    /// fixed the kind, so a mismatch is a bug in the callback.
    pub fn int(&self, index: usize) -> i32 {
        match self.values.get(index) {
            Some(ParamValue::Int(v)) => *v,
            other => panic!(
                "ValidatedParams::int({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }

    pub fn float(&self, index: usize) -> f32 {
        match self.values.get(index) {
            Some(ParamValue::Float(v)) => *v,
            other => panic!(
                "ValidatedParams::float({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }

    pub fn boolean(&self, index: usize) -> bool {
        match self.values.get(index) {
            Some(ParamValue::Bool(v)) => *v,
            other => panic!(
                "ValidatedParams::boolean({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }

    pub fn enum_index(&self, index: usize) -> u16 {
        match self.values.get(index) {
            Some(ParamValue::Enum(v)) => *v,
            other => panic!(
                "ValidatedParams::enum_index({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }

    pub fn entity(&self, index: usize) -> Option<crate::GroupId> {
        match self.values.get(index) {
            Some(ParamValue::Entity(v)) => *v,
            other => panic!(
                "ValidatedParams::entity({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }

    /// The label bytes, borrowed from the loaded map.
    pub fn str(&self, index: usize) -> &'a [u8] {
        match self.values.get(index) {
            Some(ParamValue::Str(id)) => self.strings.get(*id),
            other => panic!(
                "ValidatedParams::str({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }

    pub fn vec3(&self, index: usize) -> Vec3 {
        match self.values.get(index) {
            Some(ParamValue::Vec3(v)) => *v,
            other => panic!(
                "ValidatedParams::vec3({index}): slot {index} holds {other:?}, not the schema kind"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::program::{GroupId, StrId, StringPool};
    use alloc::vec;

    #[test]
    fn getters_follow_schema_order() {
        let pool = StringPool {
            bytes: b"gate open".to_vec(),
        };
        let values = vec![
            ParamValue::Int(-3),
            ParamValue::Float(0.5),
            ParamValue::Bool(true),
            ParamValue::Enum(1),
            ParamValue::Entity(Some(GroupId(2))),
            ParamValue::Str(StrId { start: 0, len: 9 }),
            ParamValue::Vec3([1.0, 2.0, 3.0]),
        ];
        let params = ValidatedParams {
            values: &values,
            strings: &pool,
        };
        assert_eq!(params.len(), 7);
        assert!(!params.is_empty());
        assert_eq!(params.int(0), -3);
        assert_eq!(params.float(1), 0.5);
        assert!(params.boolean(2));
        assert_eq!(params.enum_index(3), 1);
        assert_eq!(params.entity(4), Some(GroupId(2)));
        assert_eq!(params.str(5), b"gate open");
        assert_eq!(params.vec3(6), [1.0, 2.0, 3.0]);
        assert_eq!(params.get(7), None);
    }

    #[test]
    #[should_panic(expected = "slot 0")]
    fn kind_mismatch_panics_naming_index() {
        let pool = StringPool::default();
        let values = vec![ParamValue::Float(1.0)];
        let params = ValidatedParams {
            values: &values,
            strings: &pool,
        };
        let _ = params.int(0);
    }
}
