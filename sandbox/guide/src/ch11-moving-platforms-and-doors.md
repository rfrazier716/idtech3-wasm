# Moving platforms and doors

A wall that is there one second and not the next, or a floor that carries
you over a pit, has to be true in three places at once. The server must
agree with itself about where the thing is when it moves a player. The
client must draw it where the server says it is, and every frame, not
only when a snapshot arrives. And whoever stands on it has to go along.
Chapter 10 ended with a script that says "use the door". This chapter is
what `mover_use` does.

## A brush that is not part of the world

Since chapter 2 the map has had two kinds of brush. Most are *world*: the
compiler bakes them into the BSP, and the collision model and the
renderer both know them. A door or a platform is a *brush entity*: the
compiler gives it an inline model, named `*1`, `*2`, and so on, and the
entity in the lump says `"model" "*5"`. The brush stays where it was
authored. The entity holds an *offset* from there.

The game spawns a mover by asking the host to measure its brush:

```rust
{{#include ../../server/src/lib.rs:spawn_movers}}
```

`set_brush_model` gives the entity slot the model's bounds and links it
into the world, so traces and the player's own movement hit it. The host
answers with the bounds it set, and they are one unit larger on every
side than the brush you drew, which is why the course's gate, 112 units
tall with an 8 unit lip, travels 106 units and not 104. The log line at
startup says so: `mover 70 model *5 to 0 0 106 in 662 ms`.

What the map says about a mover is a few numbers, and the game decides
what they mean:

```rust
{{#include ../../server/src/movers.rs:mover_spec}}
```

```rust
{{#include ../../server/src/movers.rs:find_movers}}
```

A door slides along its `angle` (`-1` is the id Tech 3 spelling of "up")
by its own size less its `lip`. A platform travels a `move` vector. Both
have a `speed` in units a second and a `wait_ms`.

## The state machine is the SDK's

`BinaryMover` in `world-entities` is the two-position machine every door
and lift in the original game used: at rest at position 1, moving to
position 2, at rest there for `wait_ms`, moving back. It is plain data
and it decides nothing about the world. Each change returns a
*trajectory*, and the game writes that into the replicated entity
state. A door opening is `LinearStop`: start time, duration, a base and
a delta. Between the two rests, the position of the door is a function of
time:

`position(t) = base + delta * (t - start)`, clamped at the end.

The server never says "the door is at z 37". It says "it started at
server time 42,050, goes up 160 units a second for 662 ms", and everyone
computes the rest. The words travel in the entity state the snapshot
carries, so the encoding is the part both halves must agree on, and it
lives in the shared side:

```rust
{{#include ../../shared/src/mover_wire.rs:wire_kind}}
```

```rust
{{#include ../../shared/src/mover_wire.rs:read_pos}}
```

The server writes the part into the host's world and the snapshots:

```rust
{{#include ../../server/src/movers.rs:publish_part}}
```

## The client draws it at the time it is drawing

Chapter 4 said the renderer keeps no list of objects: every frame we
clear the scene and submit what we want to see. A door is one more
entity in that list. The client picks the movers out of the snapshot,
reads each one's trajectory from its words and evaluates it at
`frame.server_time_ms`, the time of *this* frame, not of the snapshot:

```rust
{{#include ../../client/src/lib.rs:collect_movers}}
```

```rust
{{#include ../../client/src/lib.rs:draw_movers}}
```

The renderer needs a model handle to draw, and the brush's handle is
registered by name, `*5`, the first time a mover that shows it is seen:

```rust
{{#include ../../client/src/lib.rs:inline_model}}
```

Because the time is the frame's, a door glides at the display's rate
between two snapshots that are 50 ms apart; it does not step twenty
times a second. This is also why nothing in the client knows what a door
*is*. It draws any entity of the mover type the server publishes.

![The platform waits at the near edge](images/sandbox-platform-boarded.png)

*The player at 860 -112 on the course's platform, moving with it at the
HUD's speed of 151: the platform set off from x 768 and the player was
carried from where they boarded (the server logged `client 0 boards mover
72` at x 791). The grey at the right is the hall's south wall.*

![Mid-gap](images/sandbox-platform-midgap.png)

*Later, over the pit, standing still at 1007 -112 on the platform, which
is carrying the player. The platform was drawn from a trajectory the
server sent once, when it set off.*

## Pushing: who is standing on it

Drawing is half of it. The server must also move the *player*. The SDK's
`try_push_mover_team` does the part that is always the same: place the
mover at its new position, find everyone the move touches, carry the
riders, and if something is in the way, put everything back. What is
game-specific is what the world is like. The game tells the pusher how
to read and write its players:

```rust
{{#include ../../server/src/movers.rs:pusher}}
```

A player *rides* a mover if the ground entity of their last step is the
mover. That is a fact the movement code already produces: the trace down
from the feet hit this entity's brush. A rider is displaced by the mover's
move. Anyone else whose box the mover now overlaps is pushed too. If a
pushed player would end up inside something solid, the pusher rolls every
change back and reports a block, and the game chooses what a block
means:

```rust
{{#include ../../server/src/movers.rs:run_part}}
```

Ours is the simplest answer: **the mover waits**. It does not crush
anyone, does not reverse, and does not push through. The time it spent
blocked is not travelled: the trajectory's start moves later by one
frame, so the door resumes from where it stopped. Stock Quake 3 reverses
a door that is blocked. Whoever writes the next game chooses.

![A door held by the player in its doorway](images/sandbox-door-held.png)

*The range's door after its three seconds, with the player standing in
the doorway. The server logged `mover 70 returning` and then `mover 70
blocked by 0`; a second later the door still had not reached the floor.
When the player stepped out, it did.*

## Try it

Build and serve as in chapter 1. At the menu press **C**, not Enter.
The game starts the second map.

## The course

The obstacle course is a second map, `course`, generated the same way as
the range and baked into the same pack. It is one long hall, and it
reuses every ingredient the book has built:

| Stretch | The obstacle | What makes it work |
|---|---|---|
| Start bay | A line on the floor | A touch volume, `start_run` (chapter 10) |
| First pit | 272 units wide | A jump and a jump in the air (chapter 8); a single jump lands in the pit |
| Landing | Checkpoint one | A touch volume that sets a register |
| Arch | 48 units of clearance | Crouch (chapter 8) |
| Second pit | 352 units wide | A platform, called by a button, waits a second, carries you 224 units |
| Far side | Checkpoint two; a door | A button opens the door |
| Pad and ledge | A 96-high ledge | A jump pad (chapter 9) |
| Ledge | The finish | A touch volume, then a teleporter back to the start |

Both pits have a hazard volume on their floor. Falling in runs the
`hazard` sequence of chapter 10, which sends you to the last checkpoint
you crossed. The map's lump for the two buttons and the movers is
the whole of the wiring:

```python
{{#include ../../maps/course/make-map.py:course_movers}}
```

![The course from the start bay](images/sandbox-course-start.png)

*The spawn, looking down the hall: the start line in yellow, the first
pit beyond it.*

![The finish](images/sandbox-course-finish.png)

*The ledge. The finish volume has fired and the script has logged
`course finished`; the teleporter at the far end sends you back to the
start bay, where crossing the start line begins a new run.*

The `course` scenario plays all of it, start to finish, with real key
presses on the shipped build: the jump and the jump in the air over the
first pit, a crouch under the arch, a strafe into the button, the ride
across the second pit, a strafe into the door's button, the pad, the
ledge, the teleporter and the start line again. The player stepped on the
platform at x 791 and stepped off at x 1107, 316 units along, across a
352-wide pit that nothing else could have crossed. The `course-hazard`
scenario jumps once from the edge, falls short, is sent to the start,
then passes, falls back in from the landing and is sent to checkpoint
one instead. The `door-blocked` scenario is the picture above.

## Honest limits

This is the chapter where the lack of prediction is most visible, so it
is stated without softening.

- **Riding is server-authoritative and not predicted.** The server
  carries the rider every 50 ms frame. The client draws the platform
  from its trajectory at the frame's own time, so it glides, but the
  camera follows the player from the latest snapshot, which carries the
  server's idea of where the rider is. The two differ by up to one frame
  of the platform's travel, 4 units for a platform at 80 units a second.
  They are not reconciled: this game's client asks the map no collision
  question, so it does not move the player along with the platform between
  snapshots. Correcting that is prediction, which this guide does not have
([chapter 12](ch12-the-course-timer.md) says what is missing).
- **No rotating movers.** Doors slide and platforms translate. The SDK
  has rotating doors, pendulums and trains; this game does not use them.
- **A blocked mover waits.** It is a game policy, not the SDK's.
- **Doors and platforms are not teams.** Each is a lone mover. A door
  made of two leaves would need the team rules the SDK documents.
- **One player is tested.** The pusher handles several riders, and the
  code does not special-case the local one, but no scenario has a second
  body in the world.
- **No sounds and no area portals.** The pack has a `door.wav` that
  nothing plays, and the area mask still never changes.
- **Hazard and checkpoints are the script's, and the script is the
  server's.** So is the timer of the next chapter.

## What is still missing

The course can be finished and it cannot be timed. It can be ridden
across a pit and the client cannot predict the ride. The next chapter
does the first: [a clock](ch12-the-course-timer.md) the server keeps and
the HUD shows. The second waits on the engine.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/6867027a/sandbox).
