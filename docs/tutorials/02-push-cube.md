---
title: "Pushing a cube: a complete tiny game"
---

# Pushing a Cube: a Complete Tiny Game

*Tutorial 2. This assumes you have read [tutorial 1, the trap
interface](01-trap-interface.md). Everything here is real, runnable code in
[`examples/push-cube/`](../../examples/push-cube/): a room, a cube, and a
player who can shove the cube across the floor. That is the whole game, and
it is enough to touch every idea from tutorial 1 with your fingers.*

## What we are building, and why it is shaped this way

One sealed room. One cube, 64 units on a side, sitting on the floor. You
spawn facing it, walk into it, and it slides. Push it into a wall and it
stops, and so do you. There are no weapons, no score, no bots. The point is
not the game; the point is that every line of it crosses the trap boundary
in a way you can point at.

The example is a *mod*, in the exact sense tutorial 1 described: a game
directory (`pushcube`) layered over OpenArena's assets with `fs_game`, the
same way any total conversion ships. It contains three things:

- a map, `maps/pushcube.bsp`, authored in caulk (our agent-first map
  editor) and compiled by a small purpose-built compiler;
- a game module, `vm/qagame.qvm`, about 1,000 lines of C, which owns the
  rules: spawning, movement, pushing;
- a cgame module, `vm/cgame.qvm`, about 750 lines, which owns presentation:
  camera, interpolation, prediction, HUD.

There is no ui module. The engine falls back to OpenArena's, which is a
nice first lesson by itself: the three modules are independent, and a mod
only replaces the ones it cares about.

Build and run it:

```sh
cd examples/push-cube && ./build.sh   # packages build/pushcube/pak0.pk3
# then, from the repo root, after ./tools/build.sh and ./tools/fetch-assets.sh:
python3 -m http.server -d dist 8000
# open http://localhost:8000/ for the engine; the pushcube pk3 is a
# game-directory overlay (fs_game=pushcube over the OpenArena assets)
```

![Spawn view: one room, one cube, and the cgame HUD](../images/pushcube-spawn.jpg)

*The whole game from spawn. The room and cube are brush geometry from the
map; the crosshair and "PUSH THE CUBE" line are the cgame HUD. Screenshots
in this tutorial were captured headlessly from the running engine with
scripted input.*

## The map: entities are data, brushes are geometry

Open `examples/push-cube/map/pushcube.map`. It was not written by hand:
`map/make-map.py` drives caulk over its MCP interface, asking for a room
shell, a cube, a spawn point, and a light, and caulk exports the `.map`.
Two kinds of thing live in that file, and keeping them apart in your head
is most of map literacy.

*Brushes* are convex chunks of solid geometry: the floor, the four walls,
the ceiling, and the cube. *Entities* are key/value blocks that say what
things mean: `worldspawn` (the room itself), `info_player_deathmatch`
(where you appear), `light`, and the interesting one:

```
{
"classname" "func_pushcube"
"origin" "0 0 32"
"model" "*1"
...one brush, x/y in [-32, 32], z in [0, 64]...
}
```

That is a *brush entity*: an entity that owns brushes. When the map
compiles, the world brushes become inline model `*0` and the cube's brush
becomes inline model `*1`, a separate rigid chunk of geometry with its own
collision hulls. The `"model" "*1"` key is how the game module will know
which chunk belongs to this entity. This is exactly the door mechanism
from tutorial 1: geometry authored in the map, behavior supplied by code.
A door slides because game code moves its entity; our cube slides because
game code moves its entity when you walk into it. Same machinery, different
verb.

Our compiler, `tools/map2bsp.py`, is deliberately tiny: axis-aligned box
brushes only, one leaf, constant lightmaps, a trivial vis lump. It exists
so the example has no external tool dependencies, and it is honest about
its limits. A real map would go through q3map2; the BSP it produces is the
same format either way, which is why the engine cannot tell the difference.

One gap worth naming: caulk's OpenArena pack does not declare
`func_pushcube`, because we invented that classname. Caulk accepts it and
exports it, but its checker flags it as unknown. That is the pack seam
working as designed: the editor knows the entities the *game* declares, and
until our game declares this one somewhere caulk can read, the warning is
correct.

## The game module: rules live here

`code/game/pushcube_game.c` is the whole game module: the guest program
the engine's server side hosts, and the only place the rules live. Its only
entry point is `vmMain`, and the engine's server side calls it with commands: `GAME_INIT`,
`GAME_CLIENT_CONNECT`, `GAME_CLIENT_THINK`, `GAME_RUN_FRAME`, and so on.
Notice what is *not* there: no main loop, no rendering, no sockets. The
engine owns time and transport; the module answers questions.

### Spawning: reading the entity string

During `GAME_INIT`, and only then, the module can walk the map's entity
string token by token with `trap_GetEntityToken`. For each block it reads
the classname and dispatches. The cube case is the heart of the example:

```c
trap_SetBrushModel( ent, model );   // model is "*1"
ent->s.eType = ET_MOVER;
ent->s.solid = SOLID_BMODEL;
```

`trap_SetBrushModel` is `G_SET_BRUSH_MODEL` from tutorial 1. It tells the
engine: this entity's collision shape is that chunk of map geometry. The
engine copies the model's bounds into `ent->r.mins/maxs`, sets
`s.modelindex`, and links the entity into its spatial index. From here on,
traces hit the cube, snapshots carry it, and the renderer can draw it, all
without the game module touching a vertex.

One subtlety the code comments dwell on, because it bites everyone once:
inline brush models keep their map-space coordinates. The cube brush was
authored at the center of the room, so an entity origin of `(0,0,0)` means
"where the mapper put it", and pushing is *displacement from authored
position*, not absolute position. Doors have the same property; a door's
closed position is its authored position, and opening is an offset.

### The published prefix: what the engine's server side may read

One contract deserves spelling out, because the word "server" hides it. The
**engine's server side** does not know the game module's private entity
layout. It only promises to look at the first two fields of every runtime
entity, `entityState_t` (the projection sent to connected clients in
snapshots) followed by `entityShared_t` (collision/linking state the
engine's server side maintains), and at `playerState_t` as the first field
of every per-connected-client record. `trap_LocateGameData()` is how the
game module tells the engine's server side where those arrays live in guest
memory and how big each element is; from then on the engine's server side
walks the arrays by that stride and reads or writes only the published
prefix fields, blind to everything after them. Anything past the prefix,
our cube's `kind`, `fallVel`, and `cubeCenter`, is the game module's alone.
Note who is who in that sentence: the *game module* owns the layout and
makes the trap call; the *engine's server side* is the reader being
constrained. Neither of them is "the server" deciding game rules.

### Movement: usercmds in, authority out

The engine's client side never tells the game module where the player is.
It sends *usercmds*: view
angles plus forward/right/up axes in [-127, 127]. `GAME_CLIENT_THINK`
reads the newest one with `trap_GetUsercmd`, turns it into a wish
direction, applies Quake-style acceleration and friction, adds gravity,
and moves the player with a slide-move loop built on `trap_Trace`. Every
position the player ever occupies was computed here, in the game module,
from inputs. That is the authority model from tutorial 1, and it is why there
is no speed hack to write against this module: there is no position report
to forge.

### The push

![Approaching the cube](../images/pushcube-approach.jpg)

*Walking into the cube. Your movement is predicted locally by cgame; the
push itself is decided by the game module.*

The slide-move loop traces the player's box along the remaining movement.
Usually it hits a wall and slides. But when the trace reports it hit the
cube entity, the loop offers the cube the same horizontal delta:

```c
if ( trace.entityNum is a cube ) {
    if ( TryPushCube( cube, pushDelta, &movedFraction ) )
        continue;   // way is clear now; retry our move
}
```

`TryPushCube` sweeps the cube's own bounds along the delta with
`trap_Trace`, ignoring itself. If the sweep is clear, the cube's
displacement updates and, critically, the entity is *relinked*:
`trap_LinkEntity` re-registers its box in the engine's spatial grid cells
at the new position. Skip the relink and you get the classic bug from
tutorial 1: the cube renders in one place and collides in another, because
rendering follows the origin while collision follows the linked cells. If
the sweep is blocked, by a wall or another cube, the push fails and the
player slides along the cube face instead. Push the cube into the east
wall and your origin stops at exactly wall minus cube minus player
half-width. We verified that number in the running engine; it is the kind
of arithmetic that tells you the whole chain, trace to relink to snapshot,
is honest.

![Mid-push, cube partway across the room](../images/pushcube-midpush.jpg)

*Mid-push, after backing off to look at it: the cube has slid east from
where the mapper put it. That displacement is the entity origin the game
module updates and relinks every tick.*

![Cube against the east wall](../images/pushcube-wall.jpg)

*The end state, viewed at an angle: cube flush with the east wall, player
stopped at exactly wall minus cube minus player half-width.*

Two more bugs we found by running it, both now commented in the code
because they are the lessons. First, spawning exactly coplanar with the
floor makes the first movement trace report `startsolid`, and a slide-move
that treats startsolid as "let them escape" lets the player fall through
the world. Upstream spawns you 9 units up and drops you in; now so do we.
Second, the cube trace must start at the brush *center*, not at the
displacement, and the linked bounds are expanded by a unit, so sweeping
them verbatim starts solid in the floor the cube rests on. Neither bug is
visible in the source. Both are obvious in the running game. That is the
argument for examples you can execute.

## The cgame module: presentation, prediction, interpolation

`code/cgame/pushcube_cgame.c` is the cgame module, the guest the engine's
client side hosts. It receives snapshots: packages the engine's server
side builds from the game module's authoritative entity states,
delta-compressed and PVS-filtered,
exactly as tutorial 1 described. Our room is one leaf, so PVS filtering is
trivial here, but the mechanism is the same one that hides a player across
the map in a real level.

Each frame, `CG_DRAW_ACTIVE_FRAME` does four things. It fetches the newest
snapshot with `trap_GetSnapshot`. It builds a scene: `trap_R_ClearScene`,
one refEntity per visible entity, cubes drawn as their inline brush model
(`trap_R_RegisterModel("*1")`), other players as OpenArena's sarge model.
It sets the camera from the snapshot's playerState. And it calls
`trap_R_RenderScene`, at which point the engine draws the BSP world plus
everything we added. The world needs no help from cgame; it is the
engine's.

Two presentation tricks deserve attention because they are where the
cgame module earns its keep.

*Interpolation.* Snapshots arrive at the engine server side's tick rate
(`sv_fps`), rendering happens
faster. The cube's origin is lerped between the previous and current
snapshot, so it glides instead of stepping. Remote players in a real game
are interpolated the same way, which is why they are always shown slightly
in the past.

*Prediction.* Your own movement cannot wait for a round trip, so cgame
integrates the newest usercmd locally and blends the predicted origin
toward each arriving snapshot, snapping if the error is large. Ours is
deliberately naive: no collision, no gravity, commented as such. Walk into
the cube and the camera may clip a hair before the snapshot corrects it.
That small dishonesty, and the correction, is the same phenomenon as the
rocket from tutorial 1: the cgame module shows you its best guess
immediately, the game module decides what actually happened, the engine's
server side snapshots that decision back, and the seam is visible exactly
when the guess was wrong.

## Snapshot replication, end to end

Trace one push through the whole system. You hold forward. The engine's
client side packs a usercmd, forwardmove 127, and sends it to the engine's
server side, which hands it to the game module. The game module
runs `ClientThink`: accelerate, trace, hit cube, sweep cube, relink cube,
advance player. The engine's server side builds a snapshot containing your playerState
and the cube's new entityState, delta-encoded against the last snapshot
you acknowledged, Huffman-coded, and sends it. Your cgame receives it,
interpolates the cube from its previous displacement to the new one,
blends your predicted origin toward the authoritative one, and renders.
A second connected client in the room (another player, with its own
engine client side and cgame module) sees the same cube move,
interpolated, a snapshot behind. Nobody told anybody anything except inputs up and state
down. That asymmetry is the architecture.

## Where to go from here

The example is a floor, not a ceiling. Natural next steps, in roughly
increasing ambition: a second cube and cube-on-cube stacking (the push
code already handles multiple cubes; carrying a player standing on one
does not work yet); a target zone and a win message, which means
configstrings and a HUD element; step-up movement so you can climb onto
the cube; a door, which is the same brush-model machinery with a trigger;
and eventually the extensions from tutorial 1, per-zone hitboxes or a
QVM-to-wasm JIT, which slot in beside the trap interface rather than
through it.

But first, push the cube into a corner and think about how you would get
it out. Every game-design problem in this engine starts exactly there:
with a rule, an entity, and a trap to ask the engine for help.
