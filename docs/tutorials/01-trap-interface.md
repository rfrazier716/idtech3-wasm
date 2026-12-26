---
title: "Building a Game on the Quake 3 Engine: The Trap Interface"
---

> **Tutorial 1 of the idtech3-wasm tutorials.** This lecture explains the trap
> interface: the numbered doors through which the three sandboxed game modules
> talk to the engine. [Tutorial 2, *Pushing a cube: a complete tiny
> game*](02-push-cube.md), builds directly on it, putting these ideas to work
> in a small game of our own. Read this one first if the words *trap*,
> *qagame*, or *cgame* are new to you.

# Building a Game on the Quake 3 Engine

*The trap interface: three virtual machines, one narrow door, and everything you can build through it*

---

Here is the one-sentence version of this whole lecture. Quake 3 is not really a game with a modding
API bolted on; it is an engine that knows how to render, mix sound, move packets, and collide boxes
against a map, plus three sandboxed programs that tell it what game to be. Those programs cannot
touch the machine. Every time one of them needs something from the outside world, it knocks on a
numbered door called a **trap**, and the engine decides whether and how to answer. If you understand
the doors, you understand the constraints of the system, and almost everything else is, as you put
it, being a bit more clever.

That framing should feel familiar from hardware. A trap is a system call, and the three game modules
are user-space processes. The engine is the kernel. It owns the devices: GPU, audio, network,
filesystem, the collision world. The modules own the policy: rules, weapons, scoring, menus, what
the HUD draws. The kernel never asks what a railgun is. The user program never gets a pointer it can
trust. Everything crosses the boundary as copied values, strings, and buffers, through a fixed table
of numbered services. That is the entire architecture, and it is why a mod written in 1999 still
runs, unmodified, inside an engine we are rewriting in Rust in 2026.

A note on sources before we start, because you asked not to reinvent the wheel. The wheel exists,
and Section 8 lists it: the ioquake3 source itself, Fabien Sanglard's QVM write-up, the old
Code3Arena tutorials, a modern modding quickstart, and the OpenArena gamecode repository. What does
not exist anywhere is a single document that walks the trap table family by family and says what
each family lets you build and where it stops. The reference material is either source code, which
tells you the signature but not the intent, or tutorials, which teach one trick at a time. So this
guide is the map; those links are the territory. Trap names, counts, and entry points below are
taken from our own harness table (`trap_signatures.json` in idtech3-wasm), which is machine-checked
against the engine headers and dispatch switches, so the numbers are not folklore.


## Terminology used in these tutorials

"Server" and "client" are the two most abused words in this architecture, so
these tutorials use the following terms precisely, and never as synonyms for
one another.

- **Engine**: the host program (ioquake3, or our Rust/Wasm descendant). It
  has two halves: a **server side**, which hosts matches, owns transport and
  the collision world, and builds snapshots; and a **client side**, which
  owns the window, input devices, renderer, and sound. A **dedicated server**
  is an engine process with only the server side initialized. A **listen
  server** is one engine process with both sides initialized (single player,
  or hosting while playing). "Server" on its own therefore has three possible
  senses in the wild: (1) the engine's server side, (2) a dedicated/listen
  server process or the machine running it, and (3) loosely, the game module
  running on it. These tutorials use senses 1 and 2 only, and say **game
  module** when they mean sense 3. When a sentence says who *decides*
  something, it names the module; when it says who *transports, hosts, or
  snapshots* something, it names the engine side.
- **Game module** (also **game VM**, file `qagame.qvm`): the sandboxed guest
  program hosted by the engine's server side. It owns the authoritative
  simulation: rules, entities, movement physics, damage, scoring. It is not
  "the server"; it runs *on* the engine's server side, one instance per
  match.
- **Cgame module** (also **cgame VM**, file `cgame.qvm`): the sandboxed guest
  hosted by the engine's client side. It owns presentation: interpreting
  snapshots, predicting the local player's movement, building the scene,
  drawing the HUD. It is not "the client"; it runs *on* the engine's client
  side.
- **UI module** (file `ui.qvm`): the sandboxed guest hosted by the engine's
  client side that owns menus. It never touches simulation.
- **Client**: also ambiguous, so disambiguated every time it matters. It can
  mean (1) the engine's client side (the half of the program), or (2) a
  connected player, i.e. one client slot on the engine's server side, with
  its own usercmd stream and snapshot stream. It never means the cgame
  module. "Your client" means sense 1 on your machine; "a second client in
  the room" means sense 2, another connected player.
- **Trap**: a numbered service a guest module calls to ask its host engine
  side for something (a trace, a file, a rendered scene). The reverse
  direction, engine calling guest, is `vmMain` with a command number. Traps
  are the guest-to-engine direction only.
- **Snapshot**: a delta-encoded package the engine's server side builds from
  the game module's published entity state and sends to one connected
  client, describing what that client may see at one server tick. The cgame
  module retrieves snapshots from the engine's client side through traps; it
  never receives them from the game module directly.
- **Entity**: two related senses, kept apart. A **map entity** is a
  key/value block authored in the map (`func_pushcube`, a spawn point). A
  **runtime entity** is a record in the game module's entity array, spawned
  from a map entity or created by game code. Only the first fields of a
  runtime entity are a published projection the engine may read (tutorial 2
  shows this); the rest is the game module's private layout.
- **Usercmd**: the input packet (buttons, view angles, movement axes) the
  engine's client side samples from devices and sends to the engine's server
  side, which hands it to the game module. It is the only thing a connected
  client is trusted to say about itself.

## 1. First, the vocabulary: engine, game, mod, pk3

People use these words loosely, so let us pin them down, because the directory layout *is* the
loading mechanism. The **engine** is the executable: ioquake3, or our Rust/Wasm descendant of it. It
contains no gameplay. A **game** is a directory of content the engine is pointed at. That directory
is selected by the `fs_game` setting, and its name is part of the game's identity: `baseq3` for
Quake 3 itself, `baseoa` for OpenArena, `etmain` for Enemy Territory, `missionpack` for Team Arena.
Inside the directory sit **pk3** files, which are ordinary zip archives with a different extension,
the successor to Quake's pak files. A pk3 holds maps, textures, models, sounds, shader scripts, and,
crucially, three bytecode files under `vm/`: `qagame.qvm`, `cgame.qvm`, and `ui.qvm`.

A **mod** is a game directory that layers on top of a base game: the engine searches the mod
directory first, then falls back to the base, so a mod only ships what it changes. A **total
conversion** is a mod that replaces essentially everything, assets included. And a standalone game
like OpenArena or Enemy Territory is not a Quake 3 mod in any meaningful sense, any more than every
Unreal game is an Unreal mod. It ships its own directory, its own assets, and its own three QVMs,
and it happens to run on an engine descended from id Tech 3. The distinction matters for us because
our browser host will boot one engine and point it at different manifests; each manifest names a
game directory's worth of content, identified by hash. Swapping the manifest swaps the game. Nothing
about the engine changes.

Launching, then, is almost anticlimactic. The OpenArena executable *is* an engine binary with
`fs_game` defaulted to `baseoa`. Run a generic ioquake3 with `+set fs_game baseoa` and you get the
same game. The engine mounts the pk3s, builds a virtual filesystem over them, and when a match
starts it loads the QVMs out of that filesystem into sandboxed memory and starts calling into them.
Which brings us to the three programs.

## 2. Three virtual machines, three jobs

Why three? Because a networked shooter is really three programs wearing one coat, and id separated
them along exactly the seams where trust and timing differ.

| Module | Runs where | Owns | Traps | Calls in our recorded scenario |
| --- | --- | --- | --- | --- |
| game (qagame) | Engine's server side (also inside a listen server / single player) | The authoritative simulation: entities, combat, items, gametype rules, bot glue | 195 | ~26,000 |
| cgame | Engine's client side | Presentation and prediction: scene submission, HUD, effects, sounds, interpolating snapshots | 99 | ~36,000 |
| ui | Engine's client side | Menus: server browser, setup screens, connect screen | 96 | ~7,000 |

*Table 1. The three QVMs. Trap counts are from our harness signature table; call counts from its recorded deterministic scenario. The ratio is the lesson: the client-side modules talk to the engine constantly, every frame, while the game module speaks in engine server ticks and the ui module barely speaks at all.*

The **game** module is the referee. It is hosted by the engine's server side, it is the only copy of the world that
counts, and no engine client side ever runs it. When you fire a rocket, your engine client side sends an input and the cgame module immediately
evaluates and shows the rocket's trajectory, collision, and effects for presentation, so the shot
feels instant; the game module flies the authoritative rocket and decides who it hurts and what the score
is, and the engine's server side snapshots the result back to connected clients. The **cgame** module is the interpreter, running on the engine's client side, of the referee's decisions. It receives
snapshots of entity state, predicts your own movement so the controls feel instant, interpolates
everyone else, and each frame builds a description of the scene and hands it to the renderer. It
also draws the HUD and triggers sounds. The **ui** module is the menus, and it is deliberately the
dumbest of the three: it can draw pictures, read keys, query game servers (dedicated/listen server processes), and set configuration
variables, and that is roughly it.

Two consequences fall out of this split immediately. First, security and fairness: a modified cgame module
cannot change the rules, because the rules live in the game module, which no engine client side ever executes, and the engine's server side can
demand that connected clients run a pristine cgame by checksum. Second, the shared-code trick: player movement
lives in `bg_pmove.c`, compiled into *both* game and cgame, so the cgame module's prediction and the
game module's authority run literally the same arithmetic. When people say Quake 3's feel is mostly the
movement code, this is the file they mean, and it is game code, not engine. A fork that changes air
control or strafe jumping is editing a module, not the kernel. Enemy Territory's different weapons,
classes, and objectives are the same story at larger scale: all module, no engine surgery.

Each module is compiled from C by a retargeted lcc compiler into assembly for a simple stack
machine, then assembled by q3asm into a .qvm file. The engine can interpret that bytecode or JIT it,
but either way the module's memory is a single flat block, every load and store is masked into that
block, and there is no libc, no threads, no file descriptors, no pointers to the outside. Floats
cross the trap boundary bit-cast through integers. It is, deliberately, a very small computer. Wasm
before Wasm, as we have discussed; the differences are in the details, not the idea.

## 3. The two directions of the conversation

Communication runs both ways, but asymmetrically, and the asymmetry is the design. Engine to module
is a single entry point, `vmMain`, called with a command number. Module to engine is the trap table.
Think interrupt vectors one way, system calls the other.

### vmMain: the engine knocks

There are 31 vmMain commands across the three modules in our table: 11 for game, 9 for cgame, 11 for
ui. The game module's list reads like the engine server side's diary of a match. `GAME_INIT` when a level loads, with the level time
and a random seed. `GAME_CLIENT_CONNECT`, `BEGIN`, `DISCONNECT` as players come and go.
`GAME_CLIENT_THINK` when a connected client's input arrives. `GAME_RUN_FRAME` once per engine server tick (`sv_fps`), which is
where entities think, missiles fly, and doors move. `BOTAI_START_FRAME` to give the bots their turn.
Cgame's list is a render loop: `CG_INIT`, then `CG_DRAW_ACTIVE_FRAME` every frame, plus key and
mouse events and a couple of queries the engine makes for crosshair identification. Ui gets
`UI_REFRESH`, key and mouse events, and `UI_SET_ACTIVE_MENU`. That is the whole inbound surface. The
engine never calls a function inside the module by name; it posts a command and the module's vmMain
switch dispatches. If you have written a driver with an ioctl table, you have seen this shape.

### Traps: the module knocks back

Inside the module, a trap looks like an ordinary C function: `trap_Trace(...)`,
`trap_R_RegisterShader(...)`. Underneath, the compiler emits a call to a negative address, the VM
runtime recognizes the negative target, and control passes to the engine's dispatch switch with the
trap number and arguments. Strings and buffers are passed as offsets into guest memory; the engine
validates and copies. Return values come back as a single integer or bit-cast float, and anything
larger is written into a guest buffer the caller provided. Synchronous, request-response, no
callbacks into the module except through vmMain, no reentrancy surprises. One trap, `G_ERROR`, never
returns at all: it raises a drop error and unwinds the level, which our table flags explicitly as a
non-returning exception. A handful of others are flagged too, because they break the plain
copy-in/copy-out pattern in instructive ways, and we will meet them below.

Now the families. There are 390 traps in total, but they cluster into six ideas, and the clusters
are where the design intent lives.

## 4. The trap families

### 4.1 World queries: the sense organs

Start with the trap that does the most work in any interesting mod: `G_TRACE`. You give it a start
point, an end point, a bounding box, an entity to ignore, and a content mask; it sweeps the box
through the world and tells you what it hit, where, how far along, and the surface normal and flags.
Hitscan weapons are a trace. Splash damage checks line of sight with traces. Player movement
collides with traces. Your hypothetical turret sees its targets with traces. Around it sit the
supporting senses: `G_POINT_CONTENTS` (what am I standing in: water, lava, solid, sky),
`G_ENTITIES_IN_BOX` (who is nearby), `G_ENTITY_CONTACT`, and the visibility queries `G_IN_PVS` and
`G_AREAS_CONNECTED`, which consult the map's precomputed potentially-visible sets and portal areas
so the game can skip work for things nobody can see or hear. Cgame has its own collision-model
versions, the `CG_CM_*` traps, because cgame prediction needs to trace against the same map on the engine's client side.

Notice what is *not* here. There is no trap that says simulate physics. There is a trap that answers
geometric questions about a static world plus linked entities, and the module builds its own physics
out of the answers, one trace at a time. That is the pattern to internalize: the engine provides
measurement, the module provides behavior. It is also why the collision world is brush-based. The
map compiles to a BSP of convex brushes, and a trace against convex solids is fast, robust plane
arithmetic, exactly the kind of thing you want in a kernel service called thousands of times a
second.

### 4.2 Entity registration: publishing into the world

Entities live in the game module's memory as a big array of structs. There is no ECS, no component
registry; a gentity is a fat struct with function pointers for think, touch, use, pain, and die, and
the game module's copy of the array is the world. But the engine's server side needs to know where entities are, for
traces, for networking, for deciding what each connected client gets told about. So the game module publishes:
`G_LINKENTITY` inserts an entity into the engine's world sectors at its current bounds,
`G_UNLINKENTITY` removes it, and `G_SET_BRUSH_MODEL` says this entity's collision shape is that
chunk of map geometry, which is how doors, plats, and rotating movers get solid form. Move an entity
and you relink it. The one genuinely impure trap in the whole interface is `G_LOCATE_GAME_DATA`: at
level start the game module hands the engine's server side the addresses of its entity array and its per-connected-client array, and
thereafter the engine's server side reads and writes the shared prefix of each struct directly in guest memory, between vmMain
calls. It is blind to everything after that prefix: the published fields are a projection of the game module's private layout, not the layout itself. Our table flags it as shared-memory registration, and it is the exception that proves the
rule. Even here the sharing is a fixed-layout struct prefix, not arbitrary pointers; the engine
knows the shape of an entity's networked state and its bounds, and nothing else about your game.

### 4.3 Presentation: submitting a scene, not drawing one

Cgame's biggest family, and the reason it makes 36,000 calls in a short scenario. The module never
touches the GPU. Instead, each frame it clears a scene, then adds things to it:
`CG_R_ADDREFENTITYTOSCENE` for models, `CG_R_ADDPOLYTOSCENE` for polygons and marks,
`CG_R_ADDLIGHTTOSCENE` for dynamic lights, and finally `CG_R_RENDERSCENE` with a camera definition,
at which point the engine renders everything submitted. Two-dimensional drawing for the HUD goes
through `CG_R_DRAWSTRETCHPIC` with a color set by `CG_R_SETCOLOR`. Assets are registered once and
referred to by handle thereafter: `CG_R_REGISTERMODEL`, `REGISTERSKIN`, `REGISTERSHADER`,
`REGISTERFONT`, and on the audio side `CG_S_REGISTERSOUND` followed by `CG_S_STARTSOUND`,
`STARTLOCALSOUND`, looping sounds, and background tracks. Ui gets the same renderer and sound traps
in miniature, which is how menus can show a spinning model of your character.

This is retained-mode rendering, and it is a gift to anyone rewriting the engine. Because the module
describes the scene rather than issuing draw calls, we can replace the entire renderer underneath,
WebGL2 today, something else tomorrow, and no mod notices. The submission list *is* the interface.
It is also why effects are game code: a railgun trail, a gib, a lightning arc are cgame deciding
which polygons and entities to submit. The engine could not care less what they mean.

### 4.4 State transfer: snapshots, configstrings, commands

How does the referee's world reach connected clients? Not through traps, mostly; the engine's server side reads
the shared entity state directly (that impure registration again), delta-compresses it into
snapshots, and ships them over the network. Cgame then pulls them back through traps:
`CG_GETCURRENTSNAPSHOTNUMBER`, `CG_GETSNAPSHOT`, `CG_GETGAMESTATE`. Input flows the other way: the
engine's client side samples your keyboard and mouse into usercmds, the cgame module reads them with
`CG_GETUSERCMD` for prediction, and the game module, hosted by the engine's server side, reads the arrived commands with
`G_GET_USERCMD` and runs the authoritative movement. The user command, a tiny struct of buttons,
angles, and movement axes, is the only thing a connected client is trusted to say about itself. Everything
else is derived.

For slower-changing shared facts there are **configstrings**: numbered strings the game module sets
with `G_SET_CONFIGSTRING` and every connected client receives reliably. Scores, team names, the current map's
shader remaps, who is holding what. Think of them as a tiny replicated key-value store with string
values, versioned by the snapshot system. And for one-off messages, `G_SEND_SERVER_COMMAND` sends a
text command to one connected client or all of them, print this, play this sound, center-print that, which
cgame retrieves with `CG_GETSERVERCOMMAND`. It is a deliberately primitive channel, strings all the
way down, and mods have built entire features on it. Primitive is fine. Primitive is portable.

### 4.5 Services: files, cvars, clock, and the missing libc

The utility family is shared by all three modules with minor variations. Files: `FS_FOPENFILE`,
`READ`, `WRITE`, `SEEK`, `GETFILELIST`, all confined to the virtual filesystem over the pk3s and the
game directory. A module can read its own config and write a log; it cannot wander the host disk.
Configuration variables: `CVAR_REGISTER`, `UPDATE`, `SET`, the engine's typed, replicated,
console-visible settings system, which is how a mod exposes its own knobs. Time: `MILLISECONDS` and
`REAL_TIME`. Console: `PRINT`, `SENDCONSOLECOMMAND`, argument access for commands the module
registered. And then the telltale family: `MEMSET`, `MEMCPY`, `STRNCPY`, `SIN`, `COS`, `ATAN2`,
`SQRT`, `FLOOR`, `CEIL`. The module has no libc, so the engine lends it one, a function at a time.
Even `SNAPVECTOR`, rounding a position to the network's fixed-point grid, is a trap, because both
sides must round identically or prediction drifts.

Two absences are worth noticing. There is no random-number trap: game code carries its own RNG,
seeded at `GAME_INIT`, which is a large part of why deterministic replay is tractable for our
harness. And there is no allocation trap: modules use static arrays and their own pool allocators
inside their flat memory. The kernel lends senses, outputs, and arithmetic. It does not lend memory
management, because it does not have to.

### 4.6 Botlib: the subsystem behind the door

The game module's 195 traps look inflated until you count the bot family: well over a hundred of
them are `BOTLIB_*`. This is the one place where a trap family is not a thin service but a whole
second engine. Botlib lives on the engine side and contains the Area Awareness System, a precomputed
navigation graph baked from the map by the bspc compiler: areas, reachabilities between them (walk,
jump, rocket-jump, teleporter), routing tables, travel times. The game module's bot AI asks
questions through traps. `BOTLIB_AAS_POINT_AREA_NUM`: which nav area am I in.
`AAS_AREA_TRAVEL_TIME_TO_GOAL_AREA`: how long to get there. `AI_CHOOSE_LTG_ITEM`: pick a long-term
goal item by fuzzy weights from the bot's character file. `AI_MOVE_TO_GOAL` and the `EA_*`
elementary-action traps turn decisions into synthetic user commands, so a bot is, from the
game module's point of view, just a connected client slot whose inputs come from botlib instead of a keyboard. There
is even chat, goal-stack, weapon-choice, and a small genetic algorithm that breeds fuzzy-logic
weights within a bot's lifetime, all behind traps.

Architecturally this is the interesting wart. Botlib is game-flavored code living in the kernel, for
historical reasons: it was shared, it was big, and the trap boundary was drawn around it rather than
through it. For our rewrite it is a self-contained port with a clean shape, entity state and world
queries in, user commands out, which is why it is sequenced as its own phase after the engine's server side.
For a mod author, the practical upshot is that bots are configurable but not really programmable
from game code; you tune character files and item weights, and if you want fundamentally different
bot brains, you are doing engine work or replacing the whole arrangement with your own AI in the
game module issuing its own user commands, which is entirely possible and is what a neural-net bot
would do.

## 5. Game code or engine work? A decision procedure

Now the question you actually asked, with the turret and the Warthog. Here is the test I would apply
to any feature idea: **does it need a new sense organ or a new output channel, or does it recombine
existing ones?** Recombination is game code. A new organ is engine work, exposed afterward as a new
trap.

The turret recombines. Spawn an entity, give it health, a think function on a timer, and a team.
Each think, scan `G_ENTITIES_IN_BOX` for enemies, confirm line of sight with `G_TRACE`, rotate
toward the target at some slew rate, and when aligned, fire: a hitscan trace or a missile entity,
damage through the same combat code every weapon uses. Upgrades are just fields on the entity and a
use function that consumes resources. Cgame draws it because its entity state arrives in snapshots
like everything else; give it a model index and an animation frame and the presentation family
handles the rest. Nothing in that paragraph needed a trap that does not exist. Enemy Territory's
weapons, classes, constructibles, and objectives are this same move at production scale, which is
the empirical proof.

The vehicle does not recombine, and it is worth being precise about why, because you *can* fake one
in game code: spawn a vehicle entity, glue the player to it, integrate a velocity, trace for
collision, copy positions each tick. People have. It drives like a sliding box, and the reasons are
structural. Real vehicle feel is a rigid body on four spring-damper suspension corners, each wheel
raycast against the world, with tire friction, weight transfer, and angular dynamics, stepped at a
rate and stability the 20 Hz game tick does not give you, and then networked with prediction so the
driver is not fighting latency. The trap interface offers traces and entity linking; it does not
offer a dynamics solver, substepping, or a predicted-vehicle state channel. So a good vehicle is
engine work: add the rigid-body simulation to the kernel, then expose it as new traps (create
vehicle, set controls, read state) that game code drives. Enemy Territory's tank is the instructive
middle case: a scripted mover on a spline, engine-supported kinematics, no driving at all. The
moment you want to *steer*, you cross the line.

Ragdolls cross it too, for the same reason: jointed rigid bodies are a solver, not a recombination.
So does raising the entity ceiling by an order of magnitude, because entity count is baked into the
shared struct layout, the snapshot format, and the network protocol; that is kernel ABI. So does a
new renderer feature that scene submission cannot express, a new audio spatialization model, or a
fundamentally different network model. Conversely, new weapons, new gametypes, classes, grappling
hooks, ladders (movement code is game code, remember), portals-as-teleporters, buildables, and
entire total conversions are module work. The Code3Arena tutorials are a good calibration set:
nearly everything they teach, grapple, classes, rotating doors, vulnerable missiles, lives on the
module side of the line.

| Feature | Side of the line | Why |
| --- | --- | --- |
| Buildable turret, upgrades, tracking | Game code | Traces + entities-in-box + think functions already exist |
| New weapon, even a strange one | Game code | Damage, projectile, effects are module decisions (ET proves it) |
| Classes, objectives, new gametype | Game code | Rules are the module's whole job |
| Ladders, grapple, movement feel | Game code | bg_pmove.c is compiled into the modules |
| Drivable vehicle with suspension | Engine, then new traps | Needs a dynamics solver, substepping, predicted state channel |
| Ragdolls | Engine, then new traps | Jointed rigid bodies are a solver |
| 10x entities / new snapshot format | Engine | Entity layout and protocol are kernel ABI |
| New bot brain (e.g. learned) | Either | Replace botlib (engine) or drive usercmds from game code |

*Table 2. The decision procedure applied. When in doubt, ask what measurement or output the feature needs that no trap currently provides.*

## 6. Extending the interface without breaking the world

Our engine will grow new traps; vehicles and ragdolls are exactly the kind of thing worth adding.
The question is how to grow the table without orphaning every existing mod, and the answer is the
same one every long-lived syscall interface converges on: never renumber, only append, and
negotiate. Concretely, our design keeps the original 390 traps bit-for-bit compatible, so OpenArena,
Enemy Territory, and retail content run untouched, the Wine strategy. New capability is offered
through a query trap: the module asks, by name, whether an extension exists and at what version, and
only then uses the new trap numbers. Compatibility is one-directional by design, and the
direction is the engine's: old modules run on the new engine forever, because the original
390 traps never move. New games built for this engine owe stock Quake III nothing; a module
that uses extension traps requires this engine, and on an old engine it simply does not run.
Graceful degradation there is not a design goal. What is worth having is a readable failure:
the editor's game-pack registry should let a pack declare which extension traps it requires,
the engine declares which it provides, and the match is checked at load, not discovered
mid-match as a bad-trap drop.

One more design rule worth stating, because it keeps the kernel honest: a new trap should be a
measurement or an output, not a policy. `trap_VehicleSetControls` is a good trap.
`trap_DriveToWaypoint` is a bad one, because it smuggles game decisions into the engine where the
next mod cannot reach them. Botlib is the cautionary tale: a hundred-plus traps of policy that every
subsequent game inherited whether it wanted them or not. Keep the organs general and the brains in
the modules.

## 7. Building your own game, concretely

So what does making a game actually look like, start to finish? You fork a gamecode tree,
OpenArena's is the friendliest starting point, and you edit three C codebases that share headers:
`game/`, `cgame/`, `ui/`, plus the shared `bg_*` files. You compile each to a .qvm with the
lcc/q3asm toolchain, or, during development, as native shared libraries so you can use a debugger,
with the engine told to load those instead (`vm_game 0` and friends); the trap interface is
identical either way, which is the point of having one. You put the QVMs in `vm/` inside a pk3 in
your game directory, alongside your maps (brush geometry compiled to BSP, with AAS baked if you want
bots), models, textures, sounds, and shader scripts. You launch the engine with `fs_game` pointing
at your directory. That is a game. A total conversion is the same recipe with more assets and more
code changed; a standalone release bundles the engine binary with the directory and a default
fs_game. In our browser host, the pk3s become manifest entries fetched by hash and cached, but the
shape the engine sees is unchanged.

A sensible first project, if you want the interface in your fingers rather than just in your head:
the turret. It touches entity spawning, think functions, traces, combat, configstrings for its
upgrade state, cgame presentation, and a HUD element, which is most of the families in one small
feature, and it never crosses the engine line. Then, as the stretch goal, fake the vehicle in game
code and feel exactly where it breaks. That discomfort is the most efficient teacher of where the
trap table ends.

## 8. The existing wheel: where to read next

Verified live on 2026-12-20. In the order I would read them:

| Resource | What it is good for | URL |
| --- | --- | --- |
| Fabien Sanglard, QVM write-up | The best single explanation of the VM itself: bytecode, sandbox, trap mechanism | fabiensanglard.net/quake3/qvm.php |
| ioquake3 source + guides | The reference engine. The trap dispatch switches (sv_game.c, cl_cgame.c, cl_ui.c) are the ground truth; Player's and SysAdmin guides cover running it | github.com/ioquake/ioq3 ; ioquake3.org/help/players-guide/ ; ioquake3.org/help/sys-admin-guide/ |
| Code3Arena tutorials (mirror) | Dozens of worked mod features: grapple, classes, ladders, rotating doors. Dated tooling, timeless module-side technique | old.mrhide.fr/code3arena/ |
| Quake3 modding quickstart (2025) | Modern setup: build ioquake3, native-library debugging, QVM builds | pythno.org/blog/posts/quake3_modding_quickstart/ |
| OpenArena gamecode | A living, complete gamecode tree to fork and read; the OAX mod form | github.com/OpenArena/gamecode |
| OpenArena wiki: Mod | Mod vs standalone terminology, client/server-side mods, pointers onward | openarena.fandom.com/wiki/Mod |
| jnz/q3vm | The QVM as a single embeddable file, with the LCC toolchain; good for understanding the sandbox in isolation | github.com/jnz/q3vm |
| Focus on Mod Programming in Quake III Arena (Holmes, 2002) | The one real book on the subject. Out of print, used copies circulate; ISBN 9781931841566 | — |

And the primary source, always: the headers `g_public.h`, `cg_public.h`, and `ui_public.h` enumerate
every trap and vmMain command with signatures in comments. Our harness table is those headers,
machine-checked. When this guide and the headers disagree, believe the headers, then tell me,
because it means the harness has a bug worth catching.

---

*Counts and trap names: idtech3-wasm harness, harness/checks/qvm-traps/trap_signatures.json (game 195 traps / 11 exports, cgame 99 / 9, ui 96 / 11) and its recorded scenario transcripts (cgame ~36k calls, game ~26k, ui ~7k). External links verified 2026-12-20; the OpenArena wiki returns 403 to automated checks but is live in search results and browsers.*
