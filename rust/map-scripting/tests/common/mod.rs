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
//! - `StockRand`: stock QVM `rand()` (`bg_lib.c`, `seed = 69069 *
//!   seed + 1`, then `seed & 0x7fff`, wrapping `int`) as a `ScriptRng`,
//!   so stock-delay tests draw what the reference game draws.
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
        (self.seed & 0x7fff) as u32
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
        let _ = (targetnames, source, target, remove_source_after);
        todo!("fill 8b")
    }

    /// `G_PickTarget`: first 32 matches, `choice[rand() % n]`.
    pub fn pick_target(targetnames: &[Option<&str>], name: &str, rand: i32) -> Option<usize> {
        let _ = (targetnames, name, rand);
        todo!("fill 8b")
    }

    /// `Use_Target_Delay` / `multi_trigger` / `func_timer_think`
    /// nextthink, `q_shared.h` `crandom()`, all `f32` (QVM doubles
    /// are 4 bytes), C truncation into `int`.
    pub fn next_think(level_time: i32, wait: f32, random: f32, rand15: i32) -> i32 {
        let _ = (level_time, wait, random, rand15);
        todo!("fill 8b")
    }

    /// `G_RunThink`: fires when `0 < nextthink <= level.time`.
    pub fn think_fires(nextthink: i32, level_time: i32) -> bool {
        let _ = (nextthink, level_time);
        todo!("fill 8b")
    }
}
