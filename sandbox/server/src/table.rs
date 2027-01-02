//! Which lump entities the game owns, and the entity number each one
//! gets.
//!
//! The engine numbers nothing in the entity lump: a map entity is
//! only text until a game decides to spawn it. This game spawns the
//! classnames it has a meaning for, in lump order, and numbers them
//! from the first slot after the seats. The same number names the
//! entity to the host (its slot in the world store), to the script
//! runtime (a member of a `targetname` group, the subject of a
//! handler) and to the client (the snapshot's entity number), so
//! every part of the server asks this table.

use alloc::vec::Vec;

use contracts::EntityNum;
use sandbox_shared as shared;
use world_entities::EntityRecord;

/// What a lump entity is made of. The behavior it has is not here:
/// it is the script's, named by the entity's `on_*` keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    JumpPad,
    Teleporter,
    /// A trigger volume that reports "touch" to the script: a touch
    /// pad, a button or a hazard.
    Touch,
    /// Like `Touch`, but the volume is grown a little, because a
    /// button is solid and the body can only ever stand against it.
    Button,
    Door,
    Platform,
    /// A point entity: a name other entities target, or a relay the
    /// script passes "use" through.
    Point,
}

/// The kind of entity a classname is, `None` for a classname this
/// game does not spawn (lights, worldspawn, the spawn point, which
/// the server reads on its own).
pub fn classify(class: &str) -> Option<Kind> {
    Some(match class {
        shared::JUMP_PAD_CLASSNAME => Kind::JumpPad,
        shared::TELEPORTER_CLASSNAME => Kind::Teleporter,
        shared::TOUCH_CLASSNAME | shared::HAZARD_CLASSNAME => Kind::Touch,
        shared::BUTTON_CLASSNAME => Kind::Button,
        shared::DOOR_CLASSNAME => Kind::Door,
        shared::PLATFORM_CLASSNAME => Kind::Platform,
        shared::TARGET_CLASSNAME | shared::TELEPORT_DEST_CLASSNAME | shared::RELAY_CLASSNAME => {
            Kind::Point
        }
        _ => return None,
    })
}

/// The numbering: record index in the lump to entity number.
#[derive(Clone, Debug, Default)]
pub struct Table {
    numbers: Vec<Option<(EntityNum, Kind)>>,
    owned: usize,
}

impl Table {
    /// Number every owned record, in lump order, from `first_slot`.
    pub fn new(records: &[EntityRecord<'_>], first_slot: usize) -> Self {
        let mut owned = 0;
        let numbers = records
            .iter()
            .map(|record| {
                let kind = record
                    .get("classname")
                    .and_then(|v| v.as_str())
                    .and_then(classify)?;
                let number = EntityNum::new((first_slot + owned) as i32, 1024)?;
                owned += 1;
                Some((number, kind))
            })
            .collect();
        Table { numbers, owned }
    }

    /// The number and kind of the record at `index`, if the game owns it.
    pub fn get(&self, index: usize) -> Option<(EntityNum, Kind)> {
        self.numbers.get(index).copied().flatten()
    }

    /// How many entities the game owns.
    pub fn owned(&self) -> usize {
        self.owned
    }

    /// Every owned entity as `(record index, number, kind)`.
    pub fn iter(&self) -> impl Iterator<Item = (usize, EntityNum, Kind)> + '_ {
        self.numbers
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.map(|(n, k)| (i, n, k)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use world_entities::parse_entity_lump;

    #[test]
    fn owned_entities_are_numbered_in_lump_order_after_the_seats() {
        let lump = b"{\n\"classname\" \"worldspawn\"\n}\n\
{\n\"classname\" \"light\"\n}\n\
{\n\"classname\" \"sandbox_door\"\n}\n\
{\n\"classname\" \"sandbox_spawn\"\n}\n\
{\n\"classname\" \"sandbox_button\"\n}\n";
        let records: Vec<_> = parse_entity_lump(lump).map_while(Result::ok).collect();
        let table = Table::new(&records, 64);
        assert_eq!(table.owned(), 2);
        assert_eq!(table.get(0), None);
        assert_eq!(
            table.get(2).map(|(n, k)| (n.get(), k)),
            Some((64, Kind::Door))
        );
        assert_eq!(table.get(3), None, "the spawn is read, not spawned");
        assert_eq!(
            table.get(4).map(|(n, k)| (n.get(), k)),
            Some((65, Kind::Button))
        );
    }
}
