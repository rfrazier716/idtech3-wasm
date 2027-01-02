//! Trigger volumes: the map entities the game interprets as
//! jump pads, teleporters and touch volumes.
//!
//! The map says *where* (a brush volume) and *to what* (`target`
//! naming another entity); the game decides what touching one
//! means. A jump pad and a teleporter are decided here, in Rust. A
//! touch volume only reports "touched" to the map's script, which
//! decides. Nothing here talks to the host: it reads the entity lump
//! into [`Spec`]s, turns a spec plus the bounds the host measured
//! for its brush into a [`Trigger`], and answers whether a player's
//! hull touches one. The server does the host calls around it.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use contracts::{EntityNum, Vec3};
use sandbox_shared as shared;
use shared::walk;
use world_entities::{EntityRecord, TargetIndex, aim_at_apex};

use crate::table::{Kind as EntityKind, Table};

/// How far a button's volume is grown on every side. A button is
/// solid, so the player's body can only ever stand against it, and
/// two boxes that share a face do not touch.
const BUTTON_MARGIN: f32 = 2.0;

// ANCHOR: trigger_types
/// What touching a trigger does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// Throw the player with this velocity.
    Launch { velocity: Vec3 },
    /// Put the player here, facing this yaw.
    Teleport { origin: Vec3, yaw: f32 },
    /// Tell the map's script this entity was touched. What happens
    /// next is the script's.
    Touch { entity: EntityNum },
}

/// A trigger volume in the world: its absolute bounds and its effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trigger {
    pub mins: Vec3,
    pub maxs: Vec3,
    pub effect: Effect,
}
// ANCHOR_END: trigger_types

/// A trigger as the map wrote it, before the host has measured its
/// brush. `model` is the `*N` the map compiler gave the brush entity.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub model: String,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Leap to peak at the apex.
    JumpPad {
        apex: Vec3,
    },
    Teleporter {
        origin: Vec3,
        yaw: f32,
    },
    /// Report to the script; `grow` widens the volume.
    Touch {
        entity: EntityNum,
        grow: f32,
    },
}

impl Spec {
    /// Finish the trigger once the brush's bounds are known. A jump
    /// pad launches from the middle of its volume, so the velocity
    /// cannot be worked out before that; an apex that is not above it
    /// has no leap that peaks there.
    pub fn resolve(&self, mins: Vec3, maxs: Vec3) -> Result<Trigger, String> {
        let effect = match self.kind {
            Kind::JumpPad { apex } => {
                let center = [
                    (mins[0] + maxs[0]) * 0.5,
                    (mins[1] + maxs[1]) * 0.5,
                    (mins[2] + maxs[2]) * 0.5,
                ];
                let velocity = aim_at_apex(center, apex, walk::GRAVITY)
                    .map_err(|fault| alloc::format!("jump pad {}: {fault:?}", self.model))?;
                Effect::Launch { velocity }
            }
            Kind::Teleporter { origin, yaw } => Effect::Teleport { origin, yaw },
            Kind::Touch { entity, grow } => {
                return Ok(Trigger {
                    mins: mins.map(|v| v - grow),
                    maxs: maxs.map(|v| v + grow),
                    effect: Effect::Touch { entity },
                });
            }
        };
        Ok(Trigger { mins, maxs, effect })
    }
}

// ANCHOR: find_specs
/// Every trigger volume in the lump, in lump order, and a line for
/// each one that could not be built (no `model`, no `target`, or a
/// `target` that names nothing of the right kind). Jump pads and
/// teleporters need their destination; a touch volume needs nothing
/// but its brush, because what it does is the script's business.
pub fn find_specs(
    records: &[EntityRecord<'_>],
    table: &Table,
) -> (Vec<(EntityNum, Spec)>, Vec<String>) {
    let mut names: TargetIndex<'_, usize> = TargetIndex::new();
    for (i, record) in records.iter().enumerate() {
        if let Some(name) = record.get("targetname") {
            names.insert(name.as_bytes(), i);
        }
    }
    let class_of = |record: &EntityRecord<'_>| {
        record
            .get("classname")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let mut specs = Vec::new();
    let mut problems = Vec::new();
    for (i, record) in records.iter().enumerate() {
        let Some((entity, entity_kind)) = table.get(i) else {
            continue;
        };
        let class = class_of(record);
        let want = match entity_kind {
            EntityKind::JumpPad => shared::TARGET_CLASSNAME,
            EntityKind::Teleporter => shared::TELEPORT_DEST_CLASSNAME,
            EntityKind::Touch | EntityKind::Button => "",
            _ => continue,
        };
        let Some(model) = record.get("model").and_then(|v| v.as_str()) else {
            problems.push(alloc::format!("{class} has no model"));
            continue;
        };
        let kind = match entity_kind {
            EntityKind::Touch | EntityKind::Button => Kind::Touch {
                entity,
                grow: if entity_kind == EntityKind::Button {
                    BUTTON_MARGIN
                } else {
                    0.0
                },
            },
            _ => {
                let target = record
                    .get("target")
                    .and_then(|name| {
                        names
                            .named(name.as_bytes())
                            .find(|&j| class_of(&records[j]) == want)
                    })
                    .map(|j| &records[j]);
                let Some(target) = target else {
                    problems.push(alloc::format!("{class} {model}: no {want} to target"));
                    continue;
                };
                let origin = target
                    .get("origin")
                    .map(|v| v.vec3_stock())
                    .unwrap_or([0.0; 3]);
                if entity_kind == EntityKind::JumpPad {
                    Kind::JumpPad { apex: origin }
                } else {
                    let yaw = target.get("angle").map(|v| v.f32_stock()).unwrap_or(0.0);
                    Kind::Teleporter { origin, yaw }
                }
            }
        };
        specs.push((
            entity,
            Spec {
                model: model.to_string(),
                kind,
            },
        ));
    }
    (specs, problems)
}
// ANCHOR_END: find_specs

// ANCHOR: touches
/// Whether a hull at `origin` overlaps the trigger's volume. Boxes
/// that only share a face do not touch.
pub fn touches(trigger: &Trigger, origin: Vec3, hull_mins: Vec3, hull_maxs: Vec3) -> bool {
    (0..3).all(|axis| {
        origin[axis] + hull_mins[axis] < trigger.maxs[axis]
            && origin[axis] + hull_maxs[axis] > trigger.mins[axis]
    })
}
// ANCHOR_END: touches

#[cfg(test)]
mod tests {
    use super::*;

    const LUMP: &[u8] = b"{\n\"classname\" \"worldspawn\"\n}\n\
{\n\"classname\" \"sandbox_jump_pad\"\n\"target\" \"up\"\n\"model\" \"*1\"\n}\n\
{\n\"classname\" \"sandbox_target\"\n\"targetname\" \"up\"\n\"origin\" \"100 0 200\"\n}\n\
{\n\"classname\" \"sandbox_teleporter\"\n\"target\" \"home\"\n\"model\" \"*2\"\n}\n\
{\n\"classname\" \"sandbox_teleport_dest\"\n\"targetname\" \"home\"\n\"origin\" \"-64 32 24\"\n\"angle\" \"90\"\n}\n";

    /// The specs a lump gives, numbered as the server numbers them.
    fn specs_of(lump: &[u8]) -> (Vec<Spec>, Vec<String>) {
        let records: Vec<_> = world_entities::parse_entity_lump(lump)
            .map_while(Result::ok)
            .collect();
        let table = Table::new(&records, 64);
        let (specs, problems) = find_specs(&records, &table);
        (specs.into_iter().map(|(_, s)| s).collect(), problems)
    }

    #[test]
    fn the_lump_gives_one_spec_per_trigger() {
        let (specs, problems) = specs_of(LUMP);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].model, "*1");
        assert_eq!(specs[1].model, "*2");
    }

    #[test]
    fn a_touch_volume_needs_no_target_and_a_button_is_grown() {
        let lump = b"{\n\"classname\" \"sandbox_trigger_touch\"\n\"model\" \"*1\"\n}\n\
{\n\"classname\" \"sandbox_button\"\n\"model\" \"*2\"\n}\n";
        let (specs, problems) = specs_of(lump);
        assert!(problems.is_empty(), "{problems:?}");
        let pad = specs[0].resolve([0.0; 3], [10.0; 3]).unwrap();
        let button = specs[1].resolve([0.0; 3], [10.0; 3]).unwrap();
        assert!(matches!(pad.effect, Effect::Touch { .. }));
        assert_eq!(pad.mins, [0.0; 3]);
        assert_eq!(button.mins, [-2.0; 3]);
        assert_eq!(button.maxs, [12.0; 3]);
    }

    #[test]
    fn a_pad_aims_from_the_middle_of_its_volume_to_peak_at_the_apex() {
        let (specs, _) = specs_of(LUMP);
        let pad = specs[0]
            .resolve([-32.0, -32.0, 0.0], [32.0, 32.0, 48.0])
            .unwrap();
        let Effect::Launch { velocity } = pad.effect else {
            panic!("a pad launches");
        };
        // Apex 176 above the launch point: t = sqrt(176 / 400), and
        // the vertical speed is g * t.
        let t = (176.0f32 / 400.0).sqrt();
        assert!(
            (velocity[2] - walk::GRAVITY * t).abs() < 0.5,
            "{velocity:?}"
        );
        // The apex is 100 units along +x, reached at time t.
        assert!((velocity[0] - 100.0 / t).abs() < 0.5, "{velocity:?}");
        assert!(velocity[1].abs() < 0.01);
    }

    #[test]
    fn a_teleporter_carries_its_exit() {
        let (specs, _) = specs_of(LUMP);
        let tele = specs[1].resolve([0.0; 3], [64.0; 3]).unwrap();
        assert_eq!(
            tele.effect,
            Effect::Teleport {
                origin: [-64.0, 32.0, 24.0],
                yaw: 90.0
            }
        );
    }

    #[test]
    fn an_apex_below_the_pad_is_refused() {
        let (specs, _) = specs_of(LUMP);
        let err = specs[0].resolve([0.0, 0.0, 300.0], [64.0, 64.0, 348.0]);
        assert!(err.is_err());
    }

    #[test]
    fn missing_pieces_are_reported_not_guessed() {
        let lump =
            b"{\n\"classname\" \"sandbox_jump_pad\"\n\"target\" \"nowhere\"\n\"model\" \"*1\"\n}\n\
{\n\"classname\" \"sandbox_teleporter\"\n\"target\" \"x\"\n}\n\
{\n\"classname\" \"sandbox_target\"\n\"targetname\" \"x\"\n\"origin\" \"0 0 0\"\n}\n";
        let (specs, problems) = specs_of(lump);
        assert!(specs.is_empty());
        assert_eq!(problems.len(), 2, "{problems:?}");
        // A target of the wrong kind does not satisfy a teleporter.
        let lump =
            b"{\n\"classname\" \"sandbox_teleporter\"\n\"target\" \"x\"\n\"model\" \"*1\"\n}\n\
{\n\"classname\" \"sandbox_target\"\n\"targetname\" \"x\"\n}\n";
        assert!(specs_of(lump).0.is_empty());
    }

    #[test]
    fn a_hull_touches_only_an_overlapping_volume() {
        let trigger = Trigger {
            mins: [0.0, 0.0, 0.0],
            maxs: [64.0, 64.0, 48.0],
            effect: Effect::Launch { velocity: [0.0; 3] },
        };
        let (mins, maxs) = (shared::PLAYER_MINS, shared::PLAYER_MAXS);
        assert!(touches(&trigger, [32.0, 32.0, 24.0], mins, maxs));
        // Standing on the volume's top face: the soles meet it, no more.
        assert!(!touches(&trigger, [32.0, 32.0, 72.0], mins, maxs));
        // Beside it, the hull's edge 1 unit short.
        assert!(!touches(&trigger, [-16.0, 32.0, 24.0], mins, maxs));
        assert!(touches(&trigger, [-14.0, 32.0, 24.0], mins, maxs));
    }
}
