# Jump pads and teleporters

The range has had a yellow square and a purple one since chapter 2, and
the game has ignored both. This chapter gives them a meaning. It is also
the first time the server reads the *entity lump* of the map for
behavior, not only for where to spawn.

## The map says where, the game says what

Recall the contract from chapter 2: a map is brushes and a list of
entities, each a bag of key/value text. The map author places a brush
and names a *classname*. What the classname does is the game's decision.
Ours are originals, not stock names:

```rust
{{#include ../../shared/src/lib.rs:trigger_classnames}}
```

The generator adds them in the same pattern as the door and the hazard:

```python
{{#include ../../maps/range/make-map.py:pad_and_teleporter}}
```

Two things to see. A trigger is a brush with the `trigger` content and no
surface, so the player walks through it. And a trigger says *to what*
with a `target`, the name of another entity with a matching
`targetname`. The pad's target is a point, `sandbox_target`, and is the
apex of the leap. The teleporter's is a `sandbox_teleport_dest`, whose
origin is where you arrive and whose `angle` is where you face. The
committed `range.map` text is regenerated from this file byte for byte.

## Reading the lump

```rust
{{#include ../../server/src/triggers.rs:find_specs}}
```

The engine-side crate `world-entities` parses the lump and builds the
`targetname` index. We walk the records, keep the two classnames, follow
each `target` to an entity of the *right kind* (a pad pointing at a
teleporter's exit is a map mistake, and becomes a line in the log, not a
silent nothing), and produce a `Spec` for each. A spec has no bounds
yet, because the bounds of a brush entity are the host's to measure:

```rust
{{#include ../../server/src/triggers.rs:trigger_types}}
```

## The jump pad solves its own velocity

The author does not write a launch velocity. They place a target at the
top of the leap and the game solves for the throw that peaks there from
the middle of the pad's volume, using the same gravity as the walk (the
solver is `aim_at_apex` in `world-entities`). A target that is not above
the pad has no such leap and is reported. For the range's pad the
launch is 515 units up and 124 across; it peaks 166 above the pad and
lands on the 96-high ledge. If someone retunes gravity, every pad on
every map still peaks where its author put the marker.

`Mover::launch` is the game's three lines: set the velocity, mark the
body airborne.

```rust
{{#include ../../shared/src/walk.rs:launch}}
```

A pad leaves the player their jump in the air: the launch is not a
jump.

## Firing on entry, not on standing

```rust
{{#include ../../server/src/lib.rs:touch_triggers}}
```

The server remembers which triggers the player was inside after the last
command. A trigger fires when the body is inside it now and was not
before. Standing on the ledge's edge or in the teleporter's exit does
not fire again, and leaving and re-entering does. One bit per trigger
(so 32 per map, which is a limit the code states) is the whole memory.

## The teleporter and its sound

`relocate` puts the body at the exit, gives it 400 units a second along
the exit's yaw, and chooses `delta_angles` so the view comes out at that
yaw with the head level whatever the client's own angles were. The
trick is the one the spawn uses in chapter 5.

The cue is the part worth reading twice. Chapter 7's cues are inferred
from two numbers that changed. A teleport cannot be: the position jumps,
and a speed-and-ground detector would call it a landing or nothing. So
the server flips one bit of the player's flags each time it teleports
them, and the client compares the bit with the last snapshot's:

```rust
{{#include ../../client/src/cues.rs:teleports}}
```

Comparing the bit instead of counting events means a dropped snapshot
cannot lose the cue: the next snapshot still differs. A session that
*starts* with the bit set does not chime, because the first snapshot
only sets the baseline. The pack's `sound/teleport.wav`, which chapter 7
synthesized and nothing played, is now played on that difference.

![The jump pad in flight](images/sandbox-pad-air.png)

*Just after walking onto the yellow pad: AIR, 125 units a second across,
and 183 up. The log shows a `cue jump`: the client's detector sees the
player leave the floor fast, and does not know why.*

![On the ledge](images/sandbox-pad-ledge.png)

*The landing on the ledge. The scenario checks the origin at 120, a
96-high ledge plus the player's own 24.*

![After the teleporter](images/sandbox-teleport-exit.png)

*The same player a moment after the purple pad, in another room, facing
the exit's yaw.*

## Honest limits

- **The server is the only place this runs.** Nothing here is predicted:
  the client sees the pad's launch when the next snapshot says so.
- **One effect per command.** If two triggers are entered in one command,
  the first in lump order wins.
- **The jump pad plays the jump cue.** Nothing tells the client it was a
  pad; only the teleporter has a marker.
- **Only the local player.** Other bodies do not use pads. There are no
  other bodies yet.
- **Two classnames decided in Rust.** The pad and the teleporter each do
  one fixed thing. The door, the touch pad, the button and the hazard
  are the next chapter's: their meaning is in a script the map ships.

The `jump-pad` scenario asserts the solver's launch numbers and the
landing, and that the pad fires once. The `teleporter` scenario asserts
the destination, one teleport cue and that the pack's sound is present
in the samples sent to the speakers, and absent in the silence before.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/28544cb78913997cae0db891802aed00acaad805/sandbox).
