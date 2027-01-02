# Touch triggers and map scripting

The range has had a door, a touch pad in front of it, a button beside it
and a purple hazard pad in the north room since chapter 2, and the game
has ignored all four. The pad and the teleporter of the last chapter
were easy: touching a pad *does one thing*, so the game hard-codes it.
Touching a touch pad is a different question. It might open a door. It
might start a clock, spawn a monster, or do nothing until a button has
been pressed first. Who decides?

In this chapter the map decides, within limits the game sets. That is
what the `map-scripting` crate is for. By the end, the door opens when
you walk onto the pad, the button opens it through a relay that waits a
quarter of a second, and the hazard pad sends you back to the spawn. The
game contains no line of Rust that says "the pad opens the door".

## Two halves: the map names, the game registers

A touch volume tells the script *that* it was touched. What happens
next is a sequence of steps the map's author wrote in a text file, out
of actions the game chose to offer. The lump only holds names.

Here is how the range's entities are placed now. Look at the keys that
start with `on_`:

```python
{{#include ../../maps/range/make-map.py:script_entities}}
```

`on_touch "press"` reads: when this entity is touched, run the sequence
called `press`. `target "range_door"` is the routing from chapter 9, the
name of the group this entity's `use` goes to. The door itself says
`on_use "use_mover"`, and the relay says `on_use "relay"`. An `on_`
value is never a step, only the name of one, so the lump cannot grow a
language. The sequences are in a file the pack carries next to the map,
`maps/range.script.json`:

```json
{{#include ../../maps/range/range.script.json}}
```

Read `press`. It prints a line, uses its targets, and then waits half a
second, and because it is marked `"on_busy": "ignore"`, touches that
arrive during the wait are dropped. That is the re-arm delay a stock
map puts in a `wait` key, here as a step. `relay` waits 250 ms and
uses *its* targets, which is the chain button, relay, door. `hazard`
announces, waits 300 ms and sends whoever touched it to a named point.

## What a map may ask for

The file calls three things: `announce`, `mover_use` and `send_to`. They
exist because the game registered them at startup, and nothing else
exists:

```rust
{{#include ../../server/src/script.rs:vocabulary}}
```

Each action has a name, a list of typed parameters and a handler.
`announce` takes a `Str` of at most 64 bytes. `send_to` takes an
`EntityRef`, a `targetname` resolved to a group when the map loads, and
an optional `Bool` that says whether the player keeps their speed. The
runtime checks every argument of every step against those schemas when
the map loads, with the byte offset of the mistake in the file. A
script that calls `delete_everything` does not run a little and fail: it
is refused whole before the first tick. One of the game's tests loads a
script with an unregistered action and asserts the finding and its
position.

The version, `SchemaVersion::new(1, 0)`, is what a map's `"schema"` says
it was written against: the same major version and a game minor at
least as new loads. Adding an action or an optional parameter is a minor
bump that breaks no map.

## Handlers do not touch the world

Look at what `announce` actually does: it pushes an `Outcome` onto a
list. The runtime calls handlers while holding its own state, so a
handler cannot be given the server. It is given a context of ours:

```rust
{{#include ../../server/src/script.rs:outcome}}
```

and the server applies the outcomes after the runtime returns:

```rust
{{#include ../../server/src/lib.rs:apply_outcomes}}
```

This is a small cost and it buys two things. The handlers are plain
functions you can test without a host: the game's tests load a lump and
a script, touch an entity and compare the list of outcomes. And a script
cannot reach anything the game did not spell out. There is no "run a
console command" action, so no map can run one.

## Touches become events

The touch volumes are the trigger volumes of chapter 9 with a new
effect. The server numbers every lump entity it understands, in lump
order, starting after the seats. The host, the script runtime and the
clients all use that one number for the entity:

```rust
{{#include ../../server/src/lib.rs:spawn_entities}}
```

After each player's movement step the server checks which volumes the
body overlaps. A pad or a teleporter does its own work; a touch volume
reports:

```rust
{{#include ../../server/src/lib.rs:touch_triggers}}
```

and the caller hands each reported entity to the script, with the
player's seat as the *activator*, the one who set the chain off:

```rust
{{#include ../../server/src/lib.rs:touch_script}}
```

As for the pad in chapter 9, a volume fires when the body *enters* it,
not on every step it stays inside. A button is a solid brick, so a body
can only ever stand against it, and boxes that share a face do not
touch. The server grows a button's volume by two units on every side.
That is the only difference between a `sandbox_button` and a
`sandbox_trigger_touch`.

## Loading, and what time means

```rust
{{#include ../../server/src/script.rs:load_script}}
```

Every entity the game owns becomes a binding: its `targetname`s, its
`target`, its `on_` keys. The companion file is read through the virtual
filesystem at `maps/<mapname>.script.json`, so the script ships inside
the same pack as the map it belongs to. The policy is `Strict`: any error
refuses the whole script, and the server logs each finding and runs the
map without one. That is a choice. A tutorial game is better off with a
loud failure than a door that silently stays shut.

Waits are exact server milliseconds, and the runtime is stepped once per
server frame:

```rust
{{#include ../../server/src/lib.rs:frame}}
```

so a 250 ms wait is five 50 ms ticks, and a wait is never shorter than
the tick that first sees it. A sequence that is waiting is a small
cursor the runtime holds; a hundred touches of the same pad do not make
a hundred cursors, because of `on_busy`.

## State and branches: the course's script

The course of the next chapter uses two more tools. The script declares
registers, small bounded integers:

```json
{{#include ../../maps/course/course.script.json}}
```

`run` is 0 before a run, 1 during it and 2 after the finish. `checkpoint`
is the furthest checkpoint reached. The guards (`"else": "abort"`) keep a
checkpoint from going backwards. The `hazard` sequence is a *forward*
branch: it reads `checkpoint` and jumps to the label that sends the
player to the right place. There are no loops in the language, and
backward branches are refused at load, so any sequence finishes in at
most as many steps as it has. Repetition is an event that a sequence
emits to itself after a wait. The timer queue and a recursion cap bound it.

## Try it

Build and serve as in chapter 1. Press Enter for the range, hold W until
you are level with the door, then strafe left onto the yellow pad. The
console shows the chain:

```text
sandbox: script: pressed
sandbox: mover 70 opening
sandbox: mover 70 at far end
```

Keep going through the doorway into the north room and onto the purple
pad:

```text
sandbox: script: hazard, back to the spawn
sandbox: client 0 sent to -128 0 30
```

![The door, opening](images/sandbox-door-opening.png)

*The player at 220 257, running at the door's wall shortly after the
pad's `press` ran. The door is the opening in the orange wall ahead; the
next chapter explains what moves it. The scenario compares this view with
the same view shut and fully open, and the three differ.*

![The open doorway from the spawn](images/sandbox-door-open-spawn.png)

*After the hazard sent the player back to the range's home point, with the
door up: the client drew `cue teleport`. The door comes back down on its
own three seconds after it finished opening.*

The `range-script` scenario drives those keys on the shipped build and
asserts the lines above, the door's whole cycle (opening, at the far end,
returning, at the start) and that the doorway picture differs between
shut and open from the same viewpoint. The `button-relay` scenario
stands in front of the button and asserts that the door does *not* open
at once, and does a quarter of a second after the press.

## Honest limits

- **Server only.** A script runs on the server. Clients never see a
  sequence; they see what it changed, in the next snapshot.
- **`announce` goes to the console.** There is no message on the HUD yet.
  A hazard here does not hurt: the game has no health. It sends you back.
- **Touches only.** The script hears "entered". There is no "left", no
  "stayed", and no event for anything but a player.
- **One sequence per event key.** An entity can bind different events,
  but the lump's `on_touch` names exactly one sequence.
- **Waits are ticks.** A wait shorter than 50 ms is 50 ms.
- **Nothing persists.** The registers start at their declared values each
  time a map loads.

The registry is also exported as JSON for authoring tools (`ActionRegistry::export_catalog`);
this game does not ship that file, and no tool reads it yet.

## What is still missing

The script can now say "use the door" and the door opens, but nothing
yet explained how a door *moves*: what the server does every tick to
put a brush somewhere else, how the client knows where to draw it, and
what happens to a player standing on top. That is the next chapter.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/6867027a/sandbox).
