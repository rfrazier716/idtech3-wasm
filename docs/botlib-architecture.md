# Botlib architecture: where the engine ends and the game begins

The one-sentence version is that the guest owns bot policy and the
engine owns bot mechanism, and the mechanism is shaped like Quake 3.
The decision-making that makes a bot feel like a player — who to
fight, when to react, how much aim error to apply, when to retreat,
what to say — lives in game space, in the `qagame` QVM guest. The
services that decision-making calls — navigation over a precompiled
area graph, routing, goal and weight arithmetic, movement execution,
input accumulation — live in engine space, in botlib. That split is
deliberate and it is mostly clean. What is not clean, and what this
document exists to inventory, is the vocabulary the mechanism speaks:
travel types named for rocket jumps and grappling hooks, movement
physics constants copied from the game's player movement code, a
second copy of the game's splash-damage formula, item and weapon
configurations that name Quake 3 content. Botlib is not a generic
navigation library with a Quake 3 game on top of it. It is a
Quake-3-shaped service API, and any work on it — the Rust port in
particular — should preserve that coupling knowingly rather than
discover it file by file.

## The two spaces

Engine space is everything that runs natively in the host process:
the server host, collision, networking, the filesystem, the QVM
interpreter, and botlib itself (`engine/code/botlib/`, 28 C files,
32,339 lines plus 3,552 lines of headers). Game space is the guest:
the `qagame` module shipped in the content packs, whose reference
source in this tree is `engine/code/game/`. The bot brain is guest
code. The `ai_*.c` files total 15,643 lines, with another 1,062 in
`g_bot.c`, and they run inside the QVM, reaching the engine only
through traps. A mod that changes weapons, gametypes, or bot
personality rewrites guest code and never touches botlib. That is the
point of the split, and it is why the same botlib layer could serve
Quake 3, Return to Castle Wolfenstein, and Enemy Territory with each
game supplying its own objective and combat logic on top.

The boundary between the spaces, for bots, is a trap range. The game
trap table carries 137 `BOTLIB_*` traps
(`engine/code/qcommon/vm_trap_table.h:138-274`). Of those, 134 reach
botlib and three are answered by the host itself:
`BOTLIB_GET_SNAPSHOT_ENTITY`, `BOTLIB_GET_CONSOLE_MESSAGE`, and
`BOTLIB_USER_COMMAND` (trap numbers 209–211). In the current tree the
134 travel through one adapter seam into C: the Rust server host
routes the ranges whole to the binder, which calls
`idt3_c_bot_trap` in `engine/code/server/sv_bot_rust.c` (888 lines),
and the adapter switches on trap number and calls through the
`botlib_export` function table. The seam ledger records exactly 12
crossings for the whole subsystem, tagged `removed_by = "8.2 Bots"`
in `binder/seams.toml`: six Rust-to-C entries (trap dispatch, setup,
shutdown, load map, and two debug-polygon services) and six C-to-Rust
read-only world queries (trace, entity trace, point contents, PVS,
BSP entity data, model bounds) that botlib calls back into the host
through. Inside C, botlib's own interface is a single entry point,
`GetBotLibAPI` (`engine/code/botlib/botlib.h:434`), which takes a
table of 21 host import callbacks and returns a table of 134
function pointers grouped as AAS, elementary actions, and AI
services.

```mermaid
flowchart TB
    subgraph game["Game space (qagame QVM guest)"]
        brain["Bot brain: ai_*.c, g_bot.c<br/>combat, aim, reaction, team orders,<br/>chat policy, travel-flag policy"]
        ucmd["BotUpdateInput: EA input<br/>converted to usercmd"]
    end
    subgraph engine["Engine space (host process)"]
        host["Rust server host + binder<br/>trap routing, 12 seams (8.2)"]
        adapter["sv_bot_rust.c adapter<br/>134 trap cases"]
        botlib["Botlib (C, 32,339 lines)<br/>AAS routing, goals, weights,<br/>movement, EA accumulation"]
        world["World queries: trace, PVS,<br/>point contents, BSP data"]
    end
    brain -->|"137 BOTLIB traps<br/>(134 reach botlib)"| host
    host --> adapter --> botlib
    botlib -->|"6 read-only callbacks"| world
    brain -->|"EA_GetInput"| ucmd
    ucmd -->|"BOTLIB_USER_COMMAND<br/>(host-answered)"| host
```

One consequence of this shape deserves emphasis, because it is easy
to get backwards. Botlib never emits a usercmd. The guest accumulates
elementary actions into a per-client input record through EA traps,
reads the record back, and converts it to a usercmd itself in
`BotUpdateInput` (`engine/code/game/ai_main.c:913`), then hands the
usercmd to the server through the host-answered
`BOTLIB_USER_COMMAND` trap. A bot therefore enters the simulation
through the same door a human client's command does, and the server
cannot tell the difference. The view angles are also guest-owned:
the brain applies aim error and reaction delay to the angles before
they ever reach the input record, which is where the human-like
imperfection is manufactured.

## Who owns what

| Concern | Owner | Where it lives |
| --- | --- | --- |
| Combat decisions, target selection, aim error, reaction delay | Guest | `engine/code/game/ai_dmq3.c` and friends |
| Team orders, CTF and objective logic, chat policy | Guest | `ai_team.c`, `ai_cmd.c`, `ai_chat.c` |
| Travel-flag policy (may this bot rocket jump, enter lava, grapple) | Guest | computed per state in `ai_dmnet.c` |
| Character meaning (what aim skill 0.7 does) | Guest | indices in `engine/code/game/chars.h` |
| Inventory meaning (what index 8 is) | Guest | indices in `engine/code/game/inv.h` |
| Area graph, routing, travel times | Engine | `be_aas_*.c` (13,956 lines) |
| Goal choice, fuzzy weights, weapon choice arithmetic | Engine | `be_ai_goal.c`, `be_ai_weight.c`, `be_ai_weap.c` |
| Movement execution along a reachability | Engine | `be_ai_move.c` |
| Character, item, weapon, chat file parsing and storage | Engine | `be_ai_char.c`, `be_ai_goal.c`, `be_ai_weap.c`, `be_ai_chat.c` |
| Elementary-action input accumulation | Engine | `be_ea.c` |
| Script and preprocessor parsing | Engine, shared | `l_precomp.c`, `l_script.c` (see the PC parser exception) |
| Entity state botlib reasons about | Guest pushes, engine stores | `BOTLIB_UPDATENTITY` into `aasworld.entities` |
| World geometry queries | Engine host answers | six read-only callbacks in `binder/seams.toml` |

The guest-side rows are policy: they decide what a bot wants. The
engine-side rows are mechanism: they compute how to get it. The
interesting rows are the ones in the middle, where the engine stores
or computes something whose meaning only the guest knows. Those are
the clean crossings, and they are genuinely clean. Characteristics
are the clearest example. Botlib parses a character file, stores
values by index, and interpolates them between skill anchors, but the
indices are guest-defined constants in `chars.h` — reaction time is
index 6, aim accuracy is index 7, per-weapon aim accuracy runs from
index 8 — and botlib never learns what any of them mean. Inventory
works the same way: goal choice consumes an integer array, and what
each index denotes is defined in the guest's `inv.h`. In both cases
the engine is a storage and arithmetic service over opaque indexed
data, which is exactly what an engine service should be.

## The clean engine work

A substantial part of botlib would survive a reskin into a different
game unchanged, because it operates on geometry and numbers rather
than on game concepts. The routing algorithm is the largest such
piece: hierarchical travel-time computation over clusters and
portals, lazily built per-area caches with LRU eviction under a
memory budget, incremental cache updates budgeted per frame. The
algorithm does not know what a rocket is; it knows areas,
reachabilities, and costs. The same holds for area geometry and
spatial queries (point-to-area, bounding-box presence, trace-area
tests), for the fuzzy-weight arithmetic that scores a goal from an
inventory vector, for the goal-stack mechanics, for the
elementary-action accumulator, and for the script parser's mechanics.
Characteristic storage and skill interpolation belong here too, for
the opacity reason above. This is the part of the subsystem that a
generic navigation library would keep, and it is most of the AAS
group plus the support files.

Two qualifications keep that statement honest. The routing algorithm
is generic, but the graph it routes over is not: reachability edges
are typed, and the types are game concepts, as the next section
details. And the movement prediction code is generic in form — it
integrates a point through friction, acceleration, and gravity — but
its constants are the game's player-movement constants, so its
predictions are only true for a game that moves like Quake 3.

## Where game concepts cross the boundary

The coupling inventory below is the heart of this document. Each row
names a game concept that lives in engine space, where it lives,
whether a game can retune it without recompiling the engine, and
what silently breaks if the game changes underneath it.

| Game concept in engine space | Where it lives | Retunable? | What breaks if the game changes |
| --- | --- | --- | --- |
| Travel-type vocabulary: rocket jump, BFG jump, grapple hook, teleport, elevator, jump pad, func_bob, double/ramp/strafe jump, ladder, swim | `.aas` file format, `aasfile.h:37-58` | No, baked into map data | A game without rocket jumping still ships the edge type; a game with a new movement verb cannot express it |
| Travel flags incl. lava, slime, flight, bridge, team exclusions | `be_aas.h:38-71` | No, compiled enum | Routing filters speak Quake 3 hazards and team rules |
| Reachability derivation (which areas connect, by what verb) | `be_aas_reach.c`, and the offline map compiler that produced the `.aas` | No | Changing jump height or knockback invalidates precomputed edges with no error anywhere |
| Player-movement physics: gravity 800, jump velocity 270, max walk velocity 320, friction, step height | `phys_*` libvars, defaults in `be_aas_move.c:79-96` | Yes, via libvars | Defaults are Quake 3 movement; a game that retunes movement but not libvars gets wrong predictions |
| Travel costs per verb (rocket jump priced at 500, teleport at 50) | `rs_*` libvars, `be_aas_move.c:98-114` | Yes, via libvars | Route choice keeps Quake 3's opinion of what a rocket jump is worth |
| Splash-damage formula for weapon jumps: radius damage 120, half self-damage, mass 200, knockback scaling | `AAS_RocketJumpZVelocity`, `be_aas_move.c:289-345` | No, constants with comments citing `p_weapon.c` | Changing rocket damage silently invalidates jump prediction and every rocket-jump edge |
| Weapon indices for rocket jump, BFG jump, grapple | `weapindex_*` libvars, defaults 5/9/10 (`botlib.h:497-499`), used in `be_ai_move.c:2701` and siblings | Yes, via libvars | The verbs themselves are Quake 3 weapons; only their slot numbers move |
| Item and weapon configurations naming Quake 3 items and weapons | `items.c`, `weapons.c` selected by `itemconfig`/`weaponconfig` libvars | Yes, content files | Goal and weapon choice reason over a Quake 3 inventory layout |
| Gametype as an engine-visible integer | `ai_gametype` libvar (`botlib.h:495`) | Set by guest | Goal logic branches on a game concept the engine had to be told about |
| Missile entity type, offhand grapple console commands | `entitytypemissile`, `offhandgrapple`, `cmd_grappleon/off` libvars | Yes, via libvars | Movement code recognizes projectiles and issues game console commands by name |
| Chat synonym, random, match, and reply files | `syn.c`, `rnd.c`, `match.c`, `rchat.c` via libvars | Yes, content files | Flavor text is content, but the matching machinery assumes Quake 3 chat structure |

Read the retunable column as a spectrum rather than a binary. The
libvar mechanism is id's acknowledgment that these numbers belong to
the game: a game can set `phys_gravity` or `weapindex_grapple` at
setup and botlib will honor it. But the defaults are Quake 3, the
vocabulary is Quake 3, and the deepest couplings — the travel-type
enum in a file format, the splash-damage constants, the reachability
derivation — have no knob at all. A game that changed rocket damage
from 120 to 90 would keep running, keep routing bots over
rocket-jump edges, and keep predicting jump heights from the old
formula. Nothing would error. The bots would simply start failing
jumps that the graph promised were possible, and the failure would
present as bad bot play rather than as a configuration error. That
silence is the real cost of the coupling, more than the constants
themselves.

## Rocket jump, end to end

Rocket jumping touches every layer, so it is worth tracing once in
full. The policy decision is the guest's. In `ai_dmnet.c`, each bot
state recomputes its travel flags, and the rocket-jump flag is set
only when the brain decides this bot, with this health, armor, ammo,
and skill, can and wants to rocket jump:
`BotCanAndWantsToRocketJump(bs)` gates `bs->tfl |= TFL_ROCKETJUMP`
(`engine/code/game/ai_dmnet.c:1692`, repeated in each state that
routes). Botlib never makes that call. The flags then travel into
botlib as an argument to routing and goal queries, and the router
treats any reachability whose travel type maps to a flag the guest
did not grant as absent. So far the boundary is clean: the guest
grants capabilities, the engine routes within them.

Below that line, everything is Quake 3. The edge the router selects
is typed `TRAVEL_ROCKETJUMP` in the `.aas` file
(`aasfile.h:49`), a type that was assigned when the map's area graph
was compiled, by derivation code that assumes Quake 3 jump physics
and rocket knockback (`be_aas_reach.c:4098` assigns the type during
reachability computation). Routing prices the edge using the
`rs_rocketjump` cost. When movement execution reaches the edge,
`BotTravel_RocketJump` (`be_ai_move.c:2701`) selects the weapon named
by the `weapindex_rocketlauncher` libvar, aims down, and fires
through the EA accumulator, so the shot itself re-enters the game as
an ordinary attack in the usercmd the guest builds. And the
prediction that the jump will clear the ledge comes from
`AAS_RocketJumpZVelocity` (`be_aas_move.c:341`), which reimplements
the game's splash damage: radius damage 120 with a comment citing
`p_weapon.c`, half damage to the owner, bot mass 200 with a comment
citing `p_client.c`, and the knockback formula the original author
labeled "the rocket jump hack" (`be_aas_move.c:331`). Botlib
contains a second copy of the game's damage physics so that it can
predict the jump it is about to attempt. The guest decided whether,
the engine decided how, and the how is a photocopy of game code.

## Data that crosses

Three kinds of data cross the boundary, and they cross in different
directions. Map data flows down once: each map ships a precompiled
`.aas` area graph beside its BSP, botlib loads it at map load, and
the header's recorded BSP checksum must match the checksum the host
presents through the `sv_mapChecksum` libvar or the load fails
(`be_aas_file.c:385`). The `.aas` is engine-format data about a game
space — areas, faces, reachabilities — computed offline from the
map, and the game never reads it. Bot configuration flows down at
spawn: character files, item weights, weapon weights, and chat files
live under `botfiles/` in the content packs, the guest asks botlib to
load them by filename (`ai_main.c:1195` loads the character, then
the weight and chat files the character names), and botlib parses
them with its script parser and stores the results. The guest
supplies the filenames and consumes the parsed values; the parsing
and storage are engine work. Live state flows both ways every frame:
the guest pushes entity state into botlib through
`BOTLIB_UPDATENTITY` so bots and items link into areas for queries,
and botlib calls back into the host through the six read-only world
queries when it needs a trace, a PVS test, or BSP entity data. The
guest mutates the world; botlib holds a read-mostly projection of it
plus its own routing caches.

## State and randomness

C botlib is a process singleton. There is one `aasworld`
(`be_aas_main.c:47`), one set of routing caches, one character cache,
and per-bot state in handle-indexed tables sized `MAX_CLIENTS+1` —
goal states, move states, chat states, weapon states
(`be_ai_goal.c:179`, `be_ai_move.c:117`, `be_ai_chat.c:200`,
`be_ai_weap.c:128`). The guest stores the small integer handles in
its own `bot_state_t` and passes them back on every call, so the
handle is the only reference game space holds into engine state.
Nothing in the design supports two botlib instances in one process,
which matters for any experiment that wants two implementations
driving different bots in the same match: the Rust replacement has
to be an instantiable struct with its own world, caches, and handle
space, and world-global calls (load map, start frame, update entity)
have to fan out to every instance.

Randomness is split the same way policy and mechanism are. Botlib
draws surprisingly little: chat synonym and message choice,
fuzzy-weight initialization and mutation, a random goal area,
movement jitter. Those draws go through `BotLib_Rand`
(`be_interface.h:58`), which is plain `rand()` in the product and a
separately seeded stream in harness matches, so bot behavior is
reproducible under test. The bulk of behavioral randomness — the
hundred-odd `random()` call sites that decide aim error, reaction,
and combat choices — is in the guest brain, drawing on the QVM's own
`rand()`. A replacement botlib therefore needs a seedable stream of
its own for repeatable experiments, but it does not need to match
the C draw sequence, because the draws that shape play are mostly
not botlib's to begin with.

## The PC parser exception

One part of botlib is not bot code at all. The `l_precomp.c` and
`l_script.c` files (3,236 and 1,445 lines) implement a C-like script
parser with a preprocessor, and botlib uses it to read character,
weight, and chat files. But cgame and ui use it too: the client host
answers their `PC_*` traps by calling straight into
`botlib_export->PC_LoadSourceHandle` and its siblings
(`engine/code/client/cl_cgame.c:738`, `cl_ui.c:1032`), with no seam
ledger entries because today it is C calling C. The parser is clean
engine work in the sense of the earlier section — tokenizing and
preprocessing are generic — but it is shared infrastructure that
happens to live in the bot subsystem, and deleting botlib C stalls
on it unless the parser is ported or split out first. The behavior
tree already flags the split (`docs/behavior-tree.md:487`, under UI
host services), and the fix plan carries it as an 8.1 item. Whether
the parser rides the botlib campaign or the UI host work is an open
sequencing decision; what is not open is that it must be decided
explicitly, because it is the one place botlib deletion touches the
client.

## Contrast with cbot

The client-side bot is the mirror image of botlib on every axis that
matters here. Cbot runs in engine space on the client, outside the
game entirely, sees only what a player client sees, and synthesizes
usercmds the way a player's input would. Botlib runs in engine space
on the server, is driven by the game guest, sees the whole world
through the area graph and pushed entity state, and never touches a
usercmd. Cbot's aim is deliberately inhuman because its job is
stressing the client, server, and network; botlib's bots are
deliberately human-like because their job is standing in for players,
and the human-like part is manufactured in the guest brain above
botlib, not in botlib itself. Confusing the two produces bad
decisions in both directions: cbot is not a botlib replacement, and
botlib is not a player substitute.

## Implications

For the Rust port, the coupling inventory is a contract list. A
faithful port preserves every row of it — travel types, physics
defaults, splash-damage constants, weapon indices, config file
formats — as named contract data in the new subsystem, because the
`.aas` files, the `botfiles/` content, and the guest brain all
already speak that vocabulary. The port's freedom is in
representation: an instantiable struct instead of globals, typed
state instead of handle tables into a singleton, a seedable RNG
instead of a shared stream. The evaluation consequence is the clean
one noted earlier: because the guest brain is identical on both
sides, a mixed match where some bot slots are driven by C botlib and
others by Rust botlib isolates exactly the mechanism this document
describes, and a frag split is attributable to navigation, goal
choice, and movement quality rather than to aim.

For the longer term, a generic botlib — one where a game declares
its travel types, its movement physics, and its item vocabulary
instead of inheriting Quake 3's — is a real and interesting design,
tracked as a design note in issue #2. It is not this campaign. The
faithful port comes first, with the coupling preserved and named;
genericizing a subsystem whose contract nobody has written down is
how the coupling survives anyway, undocumented, in the new code.
This document is the writing-down.
