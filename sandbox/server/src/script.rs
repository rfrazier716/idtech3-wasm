//! The map's script: what touching and using things means.
//!
//! The map says which entities exist and what they name: a volume
//! carries `on_touch "press"`, a door carries `on_use "use_mover"`,
//! and a button's `target` names the entities it uses. The
//! sequences those names refer to are in the map's script file
//! (`maps/<map>.script.json`, read through the pack). A lump value
//! names a sequence; it never holds behavior.
//!
//! The game decides what a map can do. It registers a small
//! vocabulary of typed actions here ([`vocabulary`]); a script that
//! calls an action that is not registered, or passes a parameter of
//! the wrong kind, is refused at load with the byte offset of the
//! mistake. An action handler does not touch the world. It records
//! what it wants as an [`Outcome`], and the server applies the
//! outcomes after the runtime returns.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::mem;

use contracts::{EntityNum, Vec3};
use map_scripting::json::JsonLimits;
use map_scripting::{
    ActionRegistry, ActionSpec, AuthoredScript, EntityBinding, EventId, EventTarget, Invocation,
    LoadError, LoadPolicy, MapScripting, ParamDefault, ParamKind, ParamSpec, RegistryError,
    RuntimeLimits, SchemaVersion, ScriptEvent, ScriptRng, StepOutcome,
};
use world_entities::EntityRecord;

use crate::table::{Kind, Table};

/// The vocabulary's version. A map's script says which it was
/// written against; the same major and a game minor at least as new
/// loads.
pub const SCHEMA: SchemaVersion = SchemaVersion::new(1, 0);

// ANCHOR: outcome
/// What a handler asked for. The runtime calls handlers while it
/// holds its own state, so a handler cannot be handed the server; it
/// writes down what it wants and the server does it afterwards.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Start, extend or reverse a mover.
    UseMover(EntityNum),
    /// Put a player at a point entity's place.
    SendTo {
        seat: usize,
        origin: Vec3,
        yaw: f32,
        keep_speed: bool,
    },
    /// A line for the console.
    Say(String),
    /// Begin the activator's timed run.
    TimerStart { seat: usize },
    /// End the activator's timed run.
    TimerStop { seat: usize },
}

/// The context every handler receives: the point entities the script
/// can send a player to, and where its outcomes go.
#[derive(Debug, Default)]
pub struct Logic {
    points: Vec<(EntityNum, Vec3, f32)>,
    out: Vec<Outcome>,
}
// ANCHOR_END: outcome

/// A small deterministic generator for the runtime's waits. The
/// sequences here never draw from it, but the runtime asks for one.
#[derive(Debug)]
struct Lcg(u32);

impl ScriptRng for Lcg {
    fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(69069).wrapping_add(1);
        self.0
    }
}

// ANCHOR: vocabulary
/// The actions a map's script may call.
pub fn vocabulary() -> Result<(ActionRegistry<Logic>, EventId), RegistryError> {
    let mut registry = ActionRegistry::new(SCHEMA);
    let touch = registry.declare_event("touch")?;
    // The script emits `use` itself, from a sequence; the game only
    // needs to declare it so a lump key can bind `on_use`.
    registry.declare_event("use")?;

    registry.register(
        ActionSpec {
            name: "announce",
            params: &[ParamSpec {
                name: "text",
                kind: ParamKind::Str { max_len: 64 },
                default: None,
            }],
            blocking: false,
            doc: "Print a line to the console.",
        },
        |logic: &mut Logic, call: &mut Invocation<'_>| {
            let text = String::from_utf8_lossy(call.params.str(0)).into_owned();
            logic
                .out
                .push(Outcome::Say(format!("sandbox: script: {text}")));
            StepOutcome::Done
        },
    )?;

    registry.register(
        ActionSpec {
            name: "mover_use",
            params: &[],
            blocking: false,
            doc: "Start the entity this handler belongs to moving, or \
                  hold it open, or reverse it.",
        },
        |logic: &mut Logic, call: &mut Invocation<'_>| match call.subject {
            Some(mover) => {
                logic.out.push(Outcome::UseMover(mover));
                StepOutcome::Done
            }
            None => StepOutcome::Abort,
        },
    )?;

    registry.register(
        ActionSpec {
            name: "send_to",
            params: &[
                ParamSpec {
                    name: "dest",
                    kind: ParamKind::EntityRef,
                    default: None,
                },
                ParamSpec {
                    name: "keep_speed",
                    kind: ParamKind::Bool,
                    default: Some(ParamDefault::Bool(false)),
                },
            ],
            blocking: false,
            doc: "Put whoever set this off at the named point: its \
                  origin, facing its angle.",
        },
        |logic: &mut Logic, call: &mut Invocation<'_>| {
            let Some(seat) = call.activator else {
                return StepOutcome::Abort;
            };
            let Some(group) = call.params.entity(0) else {
                return StepOutcome::Abort;
            };
            let Some(&point) = call.groups.members(group).first() else {
                return StepOutcome::Abort;
            };
            let Some(&(_, origin, yaw)) = logic.points.iter().find(|(e, _, _)| *e == point) else {
                return StepOutcome::Abort;
            };
            logic.out.push(Outcome::SendTo {
                seat: seat.index(),
                origin,
                yaw,
                keep_speed: call.params.boolean(1),
            });
            StepOutcome::Done
        },
    )?;
    // ANCHOR: timer_actions
    registry.register(
        ActionSpec {
            name: "timer_start",
            params: &[],
            blocking: false,
            doc: "Start the clock for whoever set this off.",
        },
        |logic: &mut Logic, call: &mut Invocation<'_>| match call.activator {
            Some(seat) => {
                logic.out.push(Outcome::TimerStart { seat: seat.index() });
                StepOutcome::Done
            }
            None => StepOutcome::Abort,
        },
    )?;

    registry.register(
        ActionSpec {
            name: "timer_stop",
            params: &[],
            blocking: false,
            doc: "Stop the clock for whoever set this off.",
        },
        |logic: &mut Logic, call: &mut Invocation<'_>| match call.activator {
            Some(seat) => {
                logic.out.push(Outcome::TimerStop { seat: seat.index() });
                StepOutcome::Done
            }
            None => StepOutcome::Abort,
        },
    )?;
    // ANCHOR_END: timer_actions
    Ok((registry, touch))
}
// ANCHOR_END: vocabulary

/// The loaded script and what runs it.
pub struct Script {
    registry: ActionRegistry<Logic>,
    runtime: MapScripting,
    logic: Logic,
    rng: Lcg,
    touch: EventId,
}

impl core::fmt::Debug for Script {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Script")
            .field("active", &self.runtime.active())
            .finish()
    }
}

/// One console line per finding, with where in the source it was.
fn findings(error: LoadError) -> Vec<String> {
    let LoadError::Rejected(report) = error;
    report
        .errors()
        .map(|d| format!("{:?} at {:?}", d.kind, d.origin))
        .collect()
}

// ANCHOR: load_script
impl Script {
    /// Load the map's script: every owned entity's names and
    /// `on_*` keys from the lump, and the sequences from the
    /// companion file. Strict: any error in the map's script refuses
    /// the whole script and returns every finding.
    pub fn load(
        records: &[EntityRecord<'_>],
        table: &Table,
        companion: Option<&[u8]>,
        seed: i32,
    ) -> Result<Script, Vec<String>> {
        let (registry, touch) =
            vocabulary().map_err(|e| alloc::vec![format!("vocabulary: {e:?}")])?;
        let mut authored = AuthoredScript::new();
        let mut points = Vec::new();
        for (index, number, kind) in table.iter() {
            let record = &records[index];
            let binding = EntityBinding::from_pairs(
                number,
                index,
                record.byte_offset(),
                record.pairs().map(|(key, value)| (key, value.as_bytes())),
            )
            .map_err(|d| alloc::vec![format!("{d:?}")])?;
            authored.bindings.push(binding);
            if kind == Kind::Point {
                let origin = record.get("origin").map_or([0.0; 3], |v| v.vec3_stock());
                let yaw = record.get("angle").map_or(0.0, |v| v.f32_stock());
                points.push((number, origin, yaw));
            }
        }
        if let Some(bytes) = companion {
            authored
                .add_companion(bytes, JsonLimits::DEFAULT)
                .map_err(|d| alloc::vec![format!("companion: {d:?}")])?;
        }
        let (runtime, _report) = MapScripting::load(
            &registry,
            &authored,
            LoadPolicy::Strict,
            RuntimeLimits::DEFAULT,
        )
        .map_err(findings)?;
        Ok(Script {
            registry,
            runtime,
            logic: Logic {
                points,
                out: Vec::new(),
            },
            rng: Lcg(seed as u32),
            touch,
        })
    }
    // ANCHOR_END: load_script

    // ANCHOR: script_emit
    /// A player touched `entity`. Starts the sequence its `on_touch`
    /// names, if any, and returns what the script asked for.
    pub fn touched(&mut self, entity: EntityNum, seat: EntityNum, now: i32) -> Vec<Outcome> {
        self.emit(entity, self.touch, Some(seat), now)
    }

    fn emit(
        &mut self,
        entity: EntityNum,
        event: EventId,
        activator: Option<EntityNum>,
        now: i32,
    ) -> Vec<Outcome> {
        self.runtime.emit_event(
            &mut self.registry,
            &mut self.logic,
            ScriptEvent {
                target: EventTarget::Entity(entity),
                event,
                activator,
            },
            now,
            &mut self.rng,
        );
        mem::take(&mut self.logic.out)
    }

    /// Resume sequences that are waiting (a hazard's pause before
    /// it sends the player back).
    pub fn tick(&mut self, now: i32) -> Vec<Outcome> {
        self.runtime
            .tick(&mut self.registry, &mut self.logic, now, &mut self.rng);
        mem::take(&mut self.logic.out)
    }
    // ANCHOR_END: script_emit

    /// A summary line for the console.
    pub fn summary(&self) -> String {
        format!(
            "sandbox: script loaded, {} actions, {} point entities",
            self.registry.action_count(),
            self.logic.points.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;
    use world_entities::parse_entity_lump;

    const LUMP: &[u8] = b"{\n\"classname\" \"worldspawn\"\n}\n\
{\n\"classname\" \"sandbox_trigger_touch\"\n\"model\" \"*1\"\n\"target\" \"gate\"\n\"on_touch\" \"press\"\n}\n\
{\n\"classname\" \"sandbox_door\"\n\"model\" \"*2\"\n\"targetname\" \"gate\"\n\"on_use\" \"open\"\n}\n\
{\n\"classname\" \"sandbox_trigger_touch\"\n\"model\" \"*3\"\n\"on_touch\" \"back\"\n}\n\
{\n\"classname\" \"sandbox_teleport_dest\"\n\"targetname\" \"home\"\n\"origin\" \"-64 32 24\"\n\"angle\" \"90\"\n}\n";

    const SCRIPT: &[u8] = br#"{
  "format": 1, "schema": [1, 0],
  "registers": [ { "name": "presses", "scope": "global", "kind": "int", "initial": 0, "min": 0, "max": 9 } ],
  "sequences": [
    { "name": "press", "on_busy": "ignore", "steps": [
        { "reg": "presses", "add": 1 },
        { "call": "announce", "args": { "text": "pressed" } },
        { "emit": "use", "to": "targets" } ] },
    { "name": "open", "steps": [ { "call": "mover_use" } ] },
    { "name": "back", "steps": [
        { "wait_ms": 200 },
        { "call": "send_to", "args": { "dest": "home" } } ] }
  ]
}"#;

    fn load(script: &[u8]) -> Result<Script, Vec<String>> {
        let records: Vec<_> = parse_entity_lump(LUMP).map_while(Result::ok).collect();
        let table = Table::new(&records, 64);
        Script::load(&records, &table, Some(script), 1)
    }

    fn entity(n: i32) -> EntityNum {
        EntityNum::new(n, 1024).unwrap()
    }

    #[test]
    fn a_touch_runs_the_named_sequence_and_uses_its_targets() {
        let mut script = load(SCRIPT).unwrap();
        // Entity 64 is the volume, 65 the door; the player is seat 0.
        let out = script.touched(entity(64), entity(0), 1000);
        assert_eq!(
            out,
            alloc::vec![
                Outcome::Say("sandbox: script: pressed".to_string()),
                Outcome::UseMover(entity(65)),
            ]
        );
    }

    #[test]
    fn the_timer_actions_name_whoever_crossed_the_line() {
        let timed = br#"{ "format": 1, "schema": [1, 0], "sequences": [
            { "name": "press", "steps": [ { "call": "timer_start" } ] },
            { "name": "open", "steps": [ { "call": "mover_use" } ] },
            { "name": "back", "steps": [ { "call": "timer_stop" } ] } ] }"#;
        let mut script = load(timed).unwrap();
        assert_eq!(
            script.touched(entity(64), entity(2), 1000),
            alloc::vec![Outcome::TimerStart { seat: 2 }]
        );
        assert_eq!(
            script.touched(entity(66), entity(2), 5000),
            alloc::vec![Outcome::TimerStop { seat: 2 }]
        );
    }

    #[test]
    fn a_wait_in_a_sequence_is_kept_across_ticks() {
        let mut script = load(SCRIPT).unwrap();
        assert!(script.touched(entity(66), entity(3), 1000).is_empty());
        assert!(script.tick(1100).is_empty(), "200 ms have not passed");
        let out = script.tick(1250);
        assert_eq!(
            out,
            alloc::vec![Outcome::SendTo {
                seat: 3,
                origin: [-64.0, 32.0, 24.0],
                yaw: 90.0,
                keep_speed: false,
            }]
        );
    }

    #[test]
    fn an_action_the_game_did_not_register_is_refused_at_load() {
        let bad = br#"{ "format": 1, "schema": [1, 0], "sequences": [
            { "name": "press", "steps": [ { "call": "delete_everything" } ] } ] }"#;
        let err = load(bad).unwrap_err();
        assert!(
            err.iter()
                .any(|l| l.contains("UnknownAction") && l.contains("byte_offset: 90")),
            "{err:?}"
        );
    }

    #[test]
    fn a_parameter_of_the_wrong_kind_is_refused_at_load() {
        let bad = br#"{ "format": 1, "schema": [1, 0], "sequences": [
            { "name": "press", "steps": [ { "call": "announce", "args": { "text": 7 } } ] },
            { "name": "open", "steps": [] }, { "name": "back", "steps": [] } ] }"#;
        assert!(load(bad).is_err());
    }

    #[test]
    fn an_entity_naming_a_sequence_the_script_lacks_is_refused() {
        let empty = br#"{ "format": 1, "schema": [1, 0], "sequences": [] }"#;
        assert!(load(empty).is_err());
    }
}
