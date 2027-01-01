//! Shared fixtures for the map-scripting tests.
//!
//! - `STOCK_LUMP`: a stock-shaped entity lump (q3map2 layout) with a
//!   trigger chain `trigger_multiple -> target_relay -> target_delay ->
//!   func_door`, a random relay over three lights, a two-relay cycle
//!   `loop_a <-> loop_b`, a `func_timer`, a `trigger_always`, an entity
//!   targeting its own `targetname`, and inline `on_<event>` keys.
//! - `COMPANION`: a format-1 companion file over the same map using
//!   every step kind.
//! - `FakeGame`: the game context; its actions record `Call`s so tests
//!   compare call logs, never internals.
//! - `StockRand`: the stock QVM generator (`bg_lib.c`, `seed = 69069 *
//!   seed + 1`, wrapping `int`) as a `ScriptRng`, returning the full
//!   32-bit state as the trait contract requires; `crandom_stock`
//!   masks the low 15 bits, so stock-delay tests still draw what the
//!   reference game draws.
//! - `oracle`: transcriptions of the stock C (C is the spec, never
//!   written from the crate docs), filled with their tests.
#![allow(dead_code)]

use map_scripting::{EntityNum, ScriptRng};

pub const STOCK_LUMP: &[u8] = br#"{
"classname" "worldspawn"
"message" "map-scripting fixture"
}
{
"classname" "trigger_multiple"
"model" "*1"
"target" "relay1"
"wait" "2"
"random" "0.5"
}
{
"classname" "target_relay"
"targetname" "relay1"
"target" "delay1"
}
{
"classname" "target_delay"
"targetname" "delay1"
"target" "gate"
"delay" "1.5"
"random" "0.25"
}
{
"classname" "func_door"
"model" "*2"
"targetname" "gate"
"scriptname" "gate_left"
"on_opened" "gate_opened"
}
{
"classname" "func_door"
"model" "*3"
"targetname" "GATE"
}
{
"classname" "target_relay"
"targetname" "pick"
"target" "lights"
"spawnflags" "4"
}
{
"classname" "light_switch"
"targetname" "lights"
}
{
"classname" "light_switch"
"targetname" "lights"
}
{
"classname" "light_switch"
"targetname" "lights"
}
{
"classname" "target_relay"
"targetname" "loop_a"
"target" "loop_b"
}
{
"classname" "target_relay"
"targetname" "loop_b"
"target" "loop_a"
}
{
"classname" "func_timer"
"targetname" "ticker"
"target" "lights"
"wait" "1"
"random" "1"
"spawnflags" "1"
}
{
"classname" "trigger_always"
"target" "gate"
}
{
"classname" "target_relay"
"targetname" "narcissus"
"target" "narcissus"
}
"#;

pub const COMPANION: &[u8] = br#"{
  "format": 1,
  "schema": [1, 0],
  "registers": [
    { "name": "stage", "scope": "global", "kind": "int", "initial": 0, "min": 0, "max": 3 },
    { "name": "flags", "scope": "entity", "kind": "bits" }
  ],
  "sequences": [
    { "name": "gate_opened", "on_busy": "ignore", "steps": [
      { "call": "announce", "args": { "msg": "gate open", "team": "red" } },
      { "reg": "stage", "add": 1 },
      { "guard": { "reg": "stage", "ge": 1 }, "else": "abort" },
      { "wait_ms": 500 },
      { "emit": "use", "to": { "group": "lights" }, "pick_one": true },
      { "guard": { "reg": "flags", "scope": "subject", "bit_set": 2 },
        "else": { "skip_to": "done" } },
      { "call": "door_move", "args": { "speed": 200, "who": "gate" } },
      { "wait_while": { "reg": "stage", "lt": 2 } },
      { "branch_if": { "reg": "stage", "eq": 3 }, "to": "done" },
      { "wait_range": [100, 300] },
      { "label": "done" },
      { "halt": true }
    ] },
    { "name": "intro", "steps": [ { "wait_stock": [1.0, 0.5] }, { "emit": "round_start", "to": "global" } ] }
  ],
  "bindings": [
    { "entity": "gate_left", "on": { "trigger": "gate_opened" } },
    { "entity": null, "on": { "round_begin": "intro" } }
  ]
}"#;

/// One recorded action call.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub action: &'static str,
    pub subject: Option<EntityNum>,
    pub activator: Option<EntityNum>,
    pub time_ms: i32,
}

/// The game context handed to every action.
#[derive(Debug, Default)]
pub struct FakeGame {
    pub calls: Vec<Call>,
    /// Remaining `Pending` answers for `door_move`, per call.
    pub door_travel_ticks: u32,
}

/// Stock QVM `rand()` as a `ScriptRng`: each draw is one stock
/// `rand()` (15 bits) widened, so `crandom_stock` sees the stock bits.
#[derive(Clone, Debug)]
pub struct StockRand {
    pub seed: i32,
}

impl ScriptRng for StockRand {
    fn next_u32(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(69069).wrapping_add(1);
        self.seed as u32
    }
}

/// A scripted stream for exact-draw tests.
#[derive(Clone, Debug)]
pub struct SeqRng {
    pub draws: Vec<u32>,
    pub next: usize,
}

impl ScriptRng for SeqRng {
    fn next_u32(&mut self) -> u32 {
        let x = self.draws[self.next % self.draws.len()];
        self.next += 1;
        x
    }
}

pub fn ent(n: i32) -> EntityNum {
    EntityNum::new(n, map_scripting::EntityNum::WORLD.get() + 2).unwrap()
}

/// Stock C transcriptions, over index arrays instead of `gentity_t`.
pub mod oracle {
    /// `G_Find` + `G_UseTargets` (`engine/code/game/g_utils.c`): the
    /// entity numbers `use`d, in order, for `source` whose `target` is
    /// `target`, over `targetnames[i]` per entity (None = no name;
    /// `Q_stricmp`), skipping `source` itself, stopping after the
    /// entity at `remove_source_after` uses (the `!ent->inuse` return).
    pub fn use_targets(
        targetnames: &[Option<&str>],
        source: usize,
        target: &str,
        remove_source_after: Option<usize>,
    ) -> Vec<usize> {
        // G_UseTargets: t = NULL; while ((t = G_Find(t, targetname,
        // ent->target)) != NULL) { if (t == ent) warn; else if
        // (t->use) t->use(t, ent, activator); if (!ent->inuse) return; }
        // G_Find scans ascending from the entity after `from`, skipping
        // !inuse and NULL names, Q_stricmp.
        let mut used = Vec::new();
        let mut from: Option<usize> = None;
        loop {
            let start = from.map_or(0, |f| f + 1);
            let found = (start..targetnames.len())
                .find(|&i| targetnames[i].is_some_and(|name| name.eq_ignore_ascii_case(target)));
            let Some(t) = found else { break };
            from = Some(t);
            if t != source {
                used.push(t);
            }
            if remove_source_after == Some(used.len()) {
                break;
            }
        }
        used
    }

    /// `G_PickTarget`: first 32 matches, `choice[rand() % n]`.
    pub fn pick_target(targetnames: &[Option<&str>], name: &str, rand: i32) -> Option<usize> {
        // G_PickTarget: collect the first MAXCHOICES (32) G_Find
        // matches, return choice[rand() % num_choices].
        let mut choice = Vec::new();
        let mut from: Option<usize> = None;
        loop {
            let start = from.map_or(0, |f| f + 1);
            let found = (start..targetnames.len())
                .find(|&i| targetnames[i].is_some_and(|n| n.eq_ignore_ascii_case(name)));
            let Some(t) = found else { break };
            from = Some(t);
            choice.push(t);
            if choice.len() == 32 {
                break;
            }
        }
        if choice.is_empty() {
            None
        } else {
            Some(choice[(rand % choice.len() as i32) as usize])
        }
    }

    /// `Use_Target_Delay` / `multi_trigger` / `func_timer_think`
    /// nextthink, `q_shared.h` `crandom()`, all `f32` (QVM doubles
    /// are 4 bytes), C truncation into `int`.
    pub fn next_think(level_time: i32, wait: f32, random: f32, rand15: i32) -> i32 {
        // ent->nextthink = level.time + (ent->wait + ent->random *
        // crandom()) * 1000; crandom() is 2.0 * (random() - 0.5),
        // random() is (rand() & 0x7fff) / ((float)0x7fff). QVM doubles
        // are 4 bytes: all f32, truncated into int.
        let crandom = 2.0f32 * ((rand15 & 0x7fff) as f32 / 32767.0f32 - 0.5f32);
        (level_time as f32 + (wait + random * crandom) * 1000.0f32) as i32
    }

    /// `G_RunThink`: fires when `0 < nextthink <= level.time`.
    pub fn think_fires(nextthink: i32, level_time: i32) -> bool {
        // G_RunThink: thinktime = ent->nextthink; if (thinktime <= 0)
        // return; if (thinktime > level.time) return; think.
        nextthink > 0 && nextthink <= level_time
    }
}

use map_scripting::{
    ActionRegistry, ActionSpec, AuthoredOp, AuthoredScript, AuthoredSequence, AuthoredStep,
    AuthoredTarget, EntityBinding, OnBusy, Origin, ParamDefault, ParamKind, ParamSpec,
    SchemaVersion, StepOutcome,
};
use std::borrow::Cow;

const DOOR_MOVE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "speed",
        kind: ParamKind::Float {
            min: 0.0,
            max: 2000.0,
        },
        default: Some(ParamDefault::Float(100.0)),
    },
    ParamSpec {
        name: "who",
        kind: ParamKind::EntityRef,
        default: Some(ParamDefault::NoEntity),
    },
];
const DOOR_TOGGLE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "speed",
        kind: ParamKind::Float {
            min: 0.0,
            max: 2000.0,
        },
        default: Some(ParamDefault::Float(100.0)),
    },
    ParamSpec {
        name: "mode",
        kind: ParamKind::Enum(&["open", "close"]),
        default: Some(ParamDefault::Enum(0)),
    },
    ParamSpec {
        name: "count",
        kind: ParamKind::Int { min: -5, max: 5 },
        default: None,
    },
];
const ANNOUNCE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "msg",
        kind: ParamKind::Str { max_len: 128 },
        default: None,
    },
    ParamSpec {
        name: "team",
        kind: ParamKind::Enum(&["red", "blue"]),
        default: Some(ParamDefault::Enum(0)),
    },
];
const AWARD_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "amount",
        kind: ParamKind::Int { min: 0, max: 1000 },
        default: Some(ParamDefault::Int(10)),
    },
    ParamSpec {
        name: "at",
        kind: ParamKind::Vec3,
        default: Some(ParamDefault::Vec3([0.0, 0.0, 0.0])),
    },
    ParamSpec {
        name: "flag",
        kind: ParamKind::Bool,
        default: Some(ParamDefault::Bool(false)),
    },
    ParamSpec {
        name: "label",
        kind: ParamKind::Str { max_len: 16 },
        default: Some(ParamDefault::Str("x")),
    },
];

fn record(
    action: &'static str,
) -> impl FnMut(&mut FakeGame, &mut map_scripting::Invocation<'_>) -> StepOutcome {
    move |game: &mut FakeGame, call: &mut map_scripting::Invocation<'_>| {
        game.calls.push(Call {
            action,
            subject: call.subject,
            activator: call.activator,
            time_ms: call.time_ms,
        });
        if action == "door_move" && game.door_travel_ticks > 0 {
            game.door_travel_ticks -= 1;
            return StepOutcome::Pending;
        }
        StepOutcome::Done
    }
}

/// The fixture game's vocabulary, version 1.2.
pub fn game_registry() -> ActionRegistry<FakeGame> {
    let mut registry = ActionRegistry::new(SchemaVersion::new(1, 2));
    registry
        .register(
            ActionSpec {
                name: "door_move",
                params: DOOR_MOVE_PARAMS,
                blocking: true,
                doc: "move a door",
            },
            record("door_move"),
        )
        .unwrap();
    registry
        .register(
            ActionSpec {
                name: "door_toggle",
                params: DOOR_TOGGLE_PARAMS,
                blocking: false,
                doc: "toggle a door",
            },
            record("door_toggle"),
        )
        .unwrap();
    registry
        .register(
            ActionSpec {
                name: "announce",
                params: ANNOUNCE_PARAMS,
                blocking: false,
                doc: "print a message",
            },
            record("announce"),
        )
        .unwrap();
    registry
        .register(
            ActionSpec {
                name: "light_toggle",
                params: &[],
                blocking: false,
                doc: "toggle a light",
            },
            record("light_toggle"),
        )
        .unwrap();
    registry
        .register(
            ActionSpec {
                name: "award_score",
                params: AWARD_PARAMS,
                blocking: false,
                doc: "award score",
            },
            record("award_score"),
        )
        .unwrap();
    registry
        .register(
            ActionSpec {
                name: "ping",
                params: &[],
                blocking: false,
                doc: "do nothing, observably",
            },
            record("ping"),
        )
        .unwrap();
    for event in ["use", "trigger", "opened", "round_begin", "round_start"] {
        registry.declare_event(event).unwrap();
    }
    registry
}

pub fn step(op: AuthoredOp<'static>) -> AuthoredStep<'static> {
    AuthoredStep {
        op,
        origin: Origin::Game,
    }
}

fn emit_targets(pick_one: bool) -> AuthoredStep<'static> {
    step(AuthoredOp::Emit {
        to: AuthoredTarget::Targets,
        event: Cow::Borrowed("use"),
        pick_one,
    })
}

/// The fixture game at `ServerGame::init`: walk the stock lump with
/// world-entities, apply its own classname table (stock keys read
/// with `FieldValue`), and add the companion file. This is game
/// policy, written here as a game would write it.
pub fn stock_script(companion: &'static [u8]) -> AuthoredScript<'static> {
    let mut script = stock_bindings();
    script
        .add_companion(companion, map_scripting::json::JsonLimits::DEFAULT)
        .expect("fixture companion parses");
    script
}

/// The lump walk and classname table only, no companion.
pub fn stock_bindings() -> AuthoredScript<'static> {
    let mut script = AuthoredScript::new();
    for record in world_entities::parse_entity_lump(STOCK_LUMP) {
        let record = record.expect("fixture lump parses");
        let index = record.index();
        let entity = ent(index as i32);
        let mut binding = EntityBinding::from_pairs(
            entity,
            index,
            record.byte_offset(),
            record.pairs().map(|(k, v)| (k, v.as_bytes())),
        )
        .expect("fixture pairs bind");
        let classname = record
            .get_last("classname")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let wait = record
            .get_last("wait")
            .map(|v| v.f32_stock())
            .unwrap_or(0.0);
        let random = record
            .get_last("random")
            .map(|v| v.f32_stock())
            .unwrap_or(0.0);
        let spawnflags = record
            .get_last("spawnflags")
            .map(|v| v.i32_stock())
            .unwrap_or(0);
        let name = format!("stock_{index}");
        let behavior: Option<(&str, OnBusy, Vec<AuthoredStep<'static>>)> = match classname {
            "trigger_multiple" => Some((
                "trigger",
                OnBusy::Ignore,
                vec![
                    emit_targets(false),
                    step(AuthoredOp::WaitStock {
                        wait_s: wait,
                        random_s: random,
                    }),
                ],
            )),
            "target_relay" => Some((
                "use",
                OnBusy::Parallel,
                vec![emit_targets(spawnflags & 4 != 0)],
            )),
            "target_delay" => {
                let delay = record
                    .get_last("delay")
                    .map(|v| v.f32_stock())
                    .unwrap_or(0.0);
                Some((
                    "use",
                    OnBusy::Restart,
                    vec![
                        step(AuthoredOp::WaitStock {
                            wait_s: delay,
                            random_s: random,
                        }),
                        emit_targets(false),
                    ],
                ))
            }
            "func_timer" => {
                // SP_func_timer clamps random to wait - FRAMETIME,
                // milliseconds from seconds (the stock quirk).
                let random = if random >= wait { wait - 100.0 } else { random };
                Some((
                    "use",
                    OnBusy::Ignore,
                    vec![
                        emit_targets(false),
                        step(AuthoredOp::WaitStock {
                            wait_s: wait,
                            random_s: random,
                        }),
                        step(AuthoredOp::Emit {
                            to: AuthoredTarget::Subject,
                            event: Cow::Borrowed("use"),
                            pick_one: false,
                        }),
                    ],
                ))
            }
            "trigger_always" => Some(("round_begin", OnBusy::Parallel, vec![emit_targets(false)])),
            // The fixture game gives doors and lights their stock
            // `use` behavior; without it the chain reaches entities
            // with no handler and the consumer log is empty.
            "func_door" => Some((
                "use",
                OnBusy::Parallel,
                vec![
                    call_args(
                        "door_move",
                        vec![
                            ("speed", map_scripting::AuthoredArg::Int(200)),
                            (
                                "who",
                                map_scripting::AuthoredArg::Text(Cow::Borrowed("gate")),
                            ),
                        ],
                    ),
                    emit_to(AuthoredTarget::Subject, "opened"),
                ],
            )),
            "light_switch" => Some(("use", OnBusy::Parallel, vec![call("light_toggle")])),
            _ => None,
        };
        if let Some((event, on_busy, steps)) = behavior {
            binding.handlers.push(map_scripting::AuthoredHandler {
                event: Cow::Borrowed(event),
                sequence: Cow::Owned(name.clone()),
                origin: Origin::Game,
            });
            script.sequences.push(AuthoredSequence {
                name: Cow::Owned(name),
                on_busy,
                steps,
                origin: Origin::Game,
            });
        }
        script.bindings.push(binding);
    }
    script
}

// ---- 8b test helpers -------------------------------------------------

use map_scripting::{
    AuthoredHandler as Handler, EventId, EventTarget, LoadPolicy, MapScripting, RuntimeLimits,
    ScriptEvent,
};

pub fn event(registry: &ActionRegistry<FakeGame>, name: &str) -> EventId {
    registry.event(name.as_bytes()).expect("declared event")
}

#[allow(clippy::too_many_arguments)]
pub fn emit(
    scripting: &mut MapScripting,
    registry: &mut ActionRegistry<FakeGame>,
    game: &mut FakeGame,
    target: EventTarget,
    name: &str,
    activator: Option<EntityNum>,
    time_ms: i32,
    rng: &mut impl ScriptRng,
) -> map_scripting::DispatchReport {
    let event = event(registry, name);
    scripting.emit_event(
        registry,
        game,
        ScriptEvent {
            target,
            event,
            activator,
        },
        time_ms,
        rng,
    )
}

pub fn load_stock() -> (ActionRegistry<FakeGame>, MapScripting) {
    let registry = game_registry();
    let script = stock_script(COMPANION);
    let (scripting, _) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .expect("fixture loads");
    (registry, scripting)
}

pub fn load_stock_limits(limits: RuntimeLimits) -> (ActionRegistry<FakeGame>, MapScripting) {
    let registry = game_registry();
    let script = stock_script(COMPANION);
    let (scripting, _) =
        MapScripting::load(&registry, &script, LoadPolicy::Strict, limits).expect("fixture loads");
    (registry, scripting)
}

pub fn seq(
    name: &'static str,
    on_busy: OnBusy,
    steps: Vec<AuthoredStep<'static>>,
) -> AuthoredSequence<'static> {
    AuthoredSequence {
        name: Cow::Borrowed(name),
        on_busy,
        steps,
        origin: Origin::Game,
    }
}

pub fn call(action: &'static str) -> AuthoredStep<'static> {
    step(AuthoredOp::Call {
        action: Cow::Borrowed(action),
        args: Vec::new(),
    })
}

pub fn call_args(
    action: &'static str,
    args: Vec<(&'static str, map_scripting::AuthoredArg<'static>)>,
) -> AuthoredStep<'static> {
    step(AuthoredOp::Call {
        action: Cow::Borrowed(action),
        args: args
            .into_iter()
            .map(|(n, v)| (Cow::Borrowed(n), v))
            .collect(),
    })
}

pub fn wait_ms(ms: i32) -> AuthoredStep<'static> {
    step(AuthoredOp::WaitMs(ms))
}

pub fn emit_to(to: AuthoredTarget<'static>, event: &'static str) -> AuthoredStep<'static> {
    step(AuthoredOp::Emit {
        to,
        event: Cow::Borrowed(event),
        pick_one: false,
    })
}

pub fn binding(
    entity: i32,
    targetnames: &[&'static str],
    target: Option<&'static str>,
    handlers: &[(&'static str, &'static str)],
) -> EntityBinding<'static> {
    EntityBinding {
        entity: ent(entity),
        targetnames: targetnames.iter().map(|n| Cow::Borrowed(*n)).collect(),
        target: target.map(Cow::Borrowed),
        scriptname: None,
        handlers: handlers
            .iter()
            .map(|(event, sequence)| Handler {
                event: Cow::Borrowed(*event),
                sequence: Cow::Borrowed(*sequence),
                origin: Origin::Game,
            })
            .collect(),
        origin: Origin::Game,
    }
}

pub fn load_custom(
    sequences: Vec<AuthoredSequence<'static>>,
    bindings: Vec<EntityBinding<'static>>,
) -> (ActionRegistry<FakeGame>, MapScripting) {
    load_custom_limits(sequences, bindings, RuntimeLimits::DEFAULT, Vec::new())
}

pub fn load_custom_limits(
    sequences: Vec<AuthoredSequence<'static>>,
    bindings: Vec<EntityBinding<'static>>,
    limits: RuntimeLimits,
    registers: Vec<map_scripting::RegisterDecl<'static>>,
) -> (ActionRegistry<FakeGame>, MapScripting) {
    let registry = game_registry();
    let mut script = AuthoredScript::new();
    script.sequences = sequences;
    script.bindings = bindings;
    script.registers = registers;
    let (scripting, report) = MapScripting::load(&registry, &script, LoadPolicy::Strict, limits)
        .unwrap_or_else(|e| panic!("custom script loads: {e:?}"));
    assert_eq!(report.errors().count(), 0, "{report:?}");
    (registry, scripting)
}

/// Load a custom script against a caller-built registry (for tests
/// whose actions queue commands).
pub fn load_with_registry(
    registry: ActionRegistry<FakeGame>,
    sequences: Vec<AuthoredSequence<'static>>,
    bindings: Vec<EntityBinding<'static>>,
) -> (ActionRegistry<FakeGame>, MapScripting) {
    let mut script = AuthoredScript::new();
    script.sequences = sequences;
    script.bindings = bindings;
    let (scripting, report) = MapScripting::load(
        &registry,
        &script,
        LoadPolicy::Strict,
        RuntimeLimits::DEFAULT,
    )
    .unwrap_or_else(|e| panic!("custom script loads: {e:?}"));
    assert_eq!(report.errors().count(), 0, "{report:?}");
    (registry, scripting)
}

/// The pinned runtime session for the determinism digest: the stock
/// fixture map, a trigger touch, ticks, a timer run and a relay
/// cycle, hashed over the recorded call log (counts and entity
/// numbers as `u64`, times as `i64`). The wasm scratch crate runs
/// this same function.
pub fn digest_session() -> u64 {
    let (mut registry, mut scripting) = load_stock();
    let mut game = FakeGame {
        door_travel_ticks: 2,
        ..FakeGame::default()
    };
    let mut rng = StockRand { seed: 12345 };
    let player = ent(20);
    emit(
        &mut scripting,
        &mut registry,
        &mut game,
        EventTarget::Entity(ent(1)),
        "trigger",
        Some(player),
        1000,
        &mut rng,
    );
    for t in (1050..=6000).step_by(50) {
        scripting.tick(&mut registry, &mut game, t, &mut rng);
        if t == 2000 {
            emit(
                &mut scripting,
                &mut registry,
                &mut game,
                EventTarget::Entity(ent(10)),
                "use",
                Some(player),
                t,
                &mut rng,
            );
        }
        if t == 3000 {
            let stage = scripting.register(b"stage").unwrap();
            let _ = scripting.write_register(stage, None, 2);
        }
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(&(game.calls.len() as u64).to_le_bytes());
    for call in &game.calls {
        feed(call.action.as_bytes());
        feed(&(call.subject.map_or(u64::MAX, |e| e.get() as u64)).to_le_bytes());
        feed(&(call.activator.map_or(u64::MAX, |e| e.get() as u64)).to_le_bytes());
        feed(&(call.time_ms as i64).to_le_bytes());
    }
    hash
}
