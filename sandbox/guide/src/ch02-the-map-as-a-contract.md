# The map as a contract

Where does the game find out where to put the player? Not in the code.
The spawn point at `-128 0 24` appears nowhere in the Rust. It is in
the map, and the game reads it from there. That makes the map half of
an agreement between the level and the game, and this chapter is about
the terms of the agreement: what the engine needs from a map file, and
what it leaves for the game to define.

## From text to BSP

The map starts life as `sandbox/maps/range/range.map`, a text file of
brushes (convex solids, each a set of planes with a material on each
face) and entities (points and brushes with key/value pairs). The
engine does not load it. It loads `maps/range.bsp`, produced by
`q3map2` in three passes, which `build_pak.py` runs one after the
other:

| Pass | What it does for us |
|---|---|
| `-bsp` | Slices the brushes into the BSP tree, and writes the entity list into the file. |
| `-vis` | Works out which parts of the map can see each other. |
| `-light` | Bakes lightmaps for the surfaces that use them. |

`build_pak.py` checks two things on the way, and both stop the build:

- **A leak.** A map has to be sealed: if there is a path from inside
  the level to the void outside, `-bsp` cannot tell inside from
  outside and leaves a `.lin` file tracing the hole. We treat its
  presence as a failed build.
- **A degenerate tree.** A BSP with one leaf or fewer means nothing
  was compiled. The builder also refuses a file that is not an `IBSP`
  version 46, the format the engine reads.

It also pins the compile date that `q3map2` writes into the header
padding, and compiles with one thread, so that building twice gives
identical bytes. Nothing reads that padding; the pin only keeps the pack
reproducible.

So the first half of the contract is format: what we hand the engine is
a sealed, compiled `IBSP` 46 file, with vis and lighting done.

## Where the maps come from

We do not write `.map` files by hand. The range is generated:
`sandbox/maps/range/make-map.py` describes the rooms in Python, drives
the Caulk authoring tool, and writes `range.map` along with a
`range.caulk.json` that records the same document. Both outputs are
committed as text, and regenerating them gives the same bytes. Building
the pack needs only `range.map`; you need Caulk (`caulk-mcp`, or
`$CAULK_MCP`) only if you want to change the range.

One thing in those files is a wart you will see. Caulk ships entity
definitions for other games and none for ours, so `make-map.py` uses
one of them purely as a document format. The first lines of `range.map`
say so:

```text
// caulk .map export (idtech3 format)
// caulk:document range
// caulk:pack openarena ffa
```

The generator then allows Caulk's one complaint about that pack (it
expects that pack's spawn classname) and nothing else, and every entity
classname in the map is our own. No OpenArena classname, shader or
asset ends up in the map, the BSP or the pack. The header goes away the
day Caulk learns about a sandbox pack.

This book is not about level design. What matters for us is that a map
is the output of a program, so it can be checked: the generator fails if
the entity census is not what it expects.

## The entity list is ours

Here is the part that surprises people who have met engines with a
fixed set of entity types. A BSP carries its entities as one block of
text: a list of `{ "key" "value" ... }` records. The engine hands that
block to the game and lets the game decide what the words mean. The
classname `sandbox_spawn` means something only because our server says
so. The shared crate is where the two sides agree on the words:

```rust
{{#include ../../shared/src/lib.rs:map_contract}}
```

The client names the map, because the client is the side that knows what
the player asked for. The server is told to run whatever map the host has
loaded, and reads the classname from its entity list. The constant lives
in `shared` so that the server and the client cannot drift apart; the
guardrails forbid either of them from importing the other.

The server finds the spawn like this:

```rust
{{#include ../../server/src/lib.rs:find_spawn}}
```

We take the first `sandbox_spawn` record, read its `origin` and its
`angle` (the direction it faces, in degrees around the vertical axis,
with 0 looking down +X), and ignore the rest. If the map has none, the
server logs a warning and spawns the player at `0 0 64` instead, so a
map without a spawn still plays but says so in the log.

The trade-off is that neither `q3map2` nor the engine checks the entity
list against anything. A typo in a classname is not an error in either:
it is an entity that no code looks for. The only check in our pipeline
is the one we wrote, which is why `make-map.py` lists every classname it
allows and counts how many of each the map must contain. The engine's
own opinion on entities stops at delivering the text.

## The client loads the same map

The menu starts a session by queueing a console command:

```rust
{{#include ../../client/src/lib.rs:start_session}}
```

`map range` makes the host start a server on `maps/range.bsp`, and then
connect the local player to it. `sv_pure 0` is set first because the
engine's pure check compares QVM checksums, and this game has no QVMs. The session guard is there
for a practical reason: the menu polls Enter every frame as well as
reacting to the key event, and without the guard one held key would
queue the command on every frame until the session began.

When the session begins, the client reads the map name back from the
server's published info and loads the world itself:

```rust
{{#include ../../client/src/lib.rs:load_world}}
```

So the same file is read twice, once by the server for its entities and
collision, once by the client for the renderer. Each half opens the map
for its own purposes, and neither asks the other for it.

## Try it: move the spawn

`range.map` is generated, so this edit is a throwaway. Change the spawn
record near the end of the file from

```text
"origin" "-128 0 24"
"angle" "0"
```

to

```text
"origin" "384 0 24"
"angle" "180"
```

then rebuild and reload:

```sh
./tools/build.sh --sandbox
```

The server's log line, `sandbox: client 0 spawned at 384 0 24`, says where
it put the player. The view now looks back along the lane, at the blue
west wall with the yellow firing line in front of it and the terrace
steps at the left edge, instead of forward at the backstop. When you are done, `git checkout
sandbox/maps/range/range.map` puts the range back. Notice what you did
not touch: no Rust. The game did not change, and the room it started in
did.

## What is still missing

At this point the game only reads one thing from the map: a spawn. The
range has doors, a touch pad, a button and a hazard in it already,
placed with classnames nothing listens for yet. Those records are the
reason the shared crate grows a vocabulary, and later chapters (jump pads
and teleporters, touch triggers and map scripting, moving platforms and
doors) give each classname a meaning. Before that we have to split the
work properly: the next chapter is about what the server owns, what the
client owns, and how they talk.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/5f66d6749a05291e940be1243ac53870694957c4/sandbox).
