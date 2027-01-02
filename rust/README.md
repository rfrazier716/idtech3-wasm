# rust

The Rust engine. It replaces the C engine subsystem by subsystem;
steering rules are in [AGENTS.md](../AGENTS.md), subsystem contracts
in [docs/architecture.md](../docs/architecture.md).

```bash
cd rust
cargo test                                             # native
cargo build --release --target wasm32-unknown-unknown
```

`rust-toolchain.toml` is the one compiler pin; guest and check-shim
crates symlink to it. The tests compare constants and tables with the C sources under
`engine/`.

`tools/check-rust-guardrails.py` checks the rules below that can be
checked mechanically; its docstring is the complete mode and policy
list. Policy files:

- `guardrails.toml`: crates and their tiers, tier rules, allowed dependencies,
  banned and nondeterministic crates, exemptions.
- `DEPENDENCIES.md`: approved third-party crates and how one is accepted.
- `wasm-imports.txt`: host functions the harness build may import.
- `host-imports-target.txt`: host functions the product may import.

`tools/check-review-triggers.py` flags symptoms of a 1:1 port: C function
and file names, integer status returns, output parameters, `MAX_*` arrays.
A finding starts a review and proves nothing.

There are no globals: no `static mut`, no `static` with interior mutability,
the binder included. State belongs to a value that the caller owns. The one
exception is `HEAP` in `host-web/src/wasm.rs`, because `GlobalAlloc` is static
by language design and the heap behind it cannot be handle-based; the
guardrail allows that name, in that file, once, and counts it in every run.

## Crates

| Crate | Contents |
|---|---|
| `abi` | QVM ABI types and constants shared with guest modules. No behavior, no dependencies |
| `deterministic-math` | Foundation (foundation tier): correctly rounded `sqrt`, deterministic `sin`/`cos`/`sin_cos` and `exp2_nonpositive` with documented bounds, `lerp`/`lerp_vec3`, `[f32; 3]` vector arithmetic, and the shared rotation math (stock angle wrap and quantization, angles-to-axis, `[x, y, z, w]` quaternions, axis rows, row-major 3x4 affine transforms, integer-time phase reduction); the same bits on every target. No dependencies, no state |
| `contracts` | Game contracts: `ServerGame` and `ClientGame`, their contexts and capability traits, ids, `GameFault`; typed word access to the stock wire layout from `abi` |
| `qvm` | Guest execution: verifies bytecode at load, interprets it, suspends at every trap |
| `netcode` | The stock wire format: messages, state deltas, connect packet compression |
| `formats` | Readers for content-pack file formats: BSP, MD3, shader script, image and sound parsing |
| `vfs` | pk3 mounting, search order, pure checks |
| `collision` | Traces, contents, visibility, area portals |
| `audio` | Channel allocation, spatialization, mixing to PCM |
| `render` | Materials, scenes, batching, and drawing through the GPU backend |
| `server` | Client slots, linking, tick, snapshot selection |
| `client` | Connection state, usercmds, snapshot history, demos |
| `bots` | AAS, routing, movement and goal services |
| `script` | Preprocessor script tokenizer behind the `PC_*` host traps; consumed by bots and runtime, depends on nothing |
| `cbot` | Client-side bot test instrument: snapshot-only decisions, usercmd intent (default off; see `docs/architecture.md`, Cbot instrument) |
| `engine` | Typed hosts and composition: drives games only through `contracts`, implements their capabilities over core; the composition root core has. Its `legacy-qvm` feature (off unless `runtime`'s forwards it) compiles the client legacy mechanism |
| `runtime` | Console, frame order, trap routing, and the QVM adapters (`qagame`, `client_game`) with their legacy capability set; the adapters, trap routing and interpreter sit behind the default-on `legacy-qvm` feature |
| `host-web` | Browser host adapters: datagram callback transport and embedding surface |
| `host-native` | Native host adapters: filesystem packs and headless running |
| `pushcube-server` | Push-cube native proof game, server side (game tier): authoritative cube and movement, contracts only |
| `pushcube-client` | Push-cube native proof game, client side (game tier): application-lifetime shell and session, contracts only |
| `pushcube-shared` | Push-cube shared game code (game tier, side `shared`): movement step and wire indices both sides use, contracts only |
| `movement` | SDK (sdk tier): swept character kinematics over game-owned state and a caller trace closure: velocity clipping, slide and step movement along any up direction, ground contact, friction, acceleration, fluid sampling, command slicing. Contracts and deterministic-math; no game policy |
| `sync` | SDK (sdk tier): replication mechanism over game-owned state: trajectory position and velocity with caller gravity, predictable event rings, a two-snapshot interpolation timeline over `Snapshots` with PVS enter/leave and discontinuity events, and prediction replay of unacknowledged usercmds through a game step closure with a saved-state cache and error decay. Entity identity comes from game closures, never wire-word offsets. Contracts and deterministic-math |
| `antilag` | SDK (sdk tier): server-side backward reconciliation over game-owned state: per-slot history rings of game samples with epoch-checked reset, sandwich search and interpolation through the game's `Interpolate`, range and ray-corridor culling and a contact exclusion list, and a scoped rewind that backs up present state once per slot and restores every touched slot through game closures however the query ends. Target time, candidates and hits are game policy. Contracts and deterministic-math |
| `anim` | SDK (sdk tier): animation evaluation over game-owned state in two layers that share no state. Layer 1: the stock frame-indexed clip runner and swing-angle chase damping, writing `frame`, `old_frame` and `back_lerp` into `SceneEntity`. Layer 2: rig and clip-set loading from anim's own versioned little-endian blob (written by its `bake` module), N-layer masked pose evaluation with crossfades and additive overlays in integer game time, socket frames, skinning palettes and relative-space oriented hit boxes. Output types are anim's own with no contract status until #116. No humanoid fields, clip-selection policy, wire packing, IK, ragdoll or tracing. Contracts and deterministic-math |
| `world-entities` | SDK (sdk tier): map entities and brush movers over game-owned state. Zero-copy walking of the BSP entity lump with the stock tokenizer rules and faults instead of panics, typed reads in two strictness levels (the stock QVM `atoi`/`atof`/`sscanf` quirks, or strict), stock angles and `movedir`, and `targetname` lookup; the one rider transform server pushing and client prediction share; the jump-pad apex solver. Binary (linear and rotating-door), train, rotating, bobbing and pendulum movers in integer milliseconds emitting `sync` trajectories and arrivals, and atomic mover-team pushing over the game's `PushWorld` that rolls every pushed entity and moved part back on a block. Spawn tables, gametype filters, pushability, blocking policy, triggers and scripting are the game's. Contracts, deterministic-math and sync |
| `ui` | SDK (sdk tier): 2D presentation mechanism over game-owned state, client side. A virtual canvas mapped onto `Draw2d::display()` under left, center, right or stretch anchors (stock cgame stretch and q3_ui widescreen bias as two of them), with the inverse projection and one visible-area clamp the pointer cursor and hit tests share; filled and outlined rectangles, pictures and bars; grid-charset, registered-font or game-defined glyph text with stock Quake color escapes or a game palette, drop shadows, alignment, truncation and measurement; immediate-mode focus routing, buttons, toggles, sliders, cycle selectors, a text field, a scrolling list and a modal screen stack, decoded from stock key numbers once and answering typed actions plus a feedback hint. No `.menu` scripting, cvars, bindings, HUD content or host calls: catcher, cursor mode, commands and sounds stay the game's. Contracts only |
| `vfx` | SDK (sdk tier): client-only transient visual effects over game-owned state. Fixed-capacity effect pools of the game's own type that evict the oldest when full and step oldest to newest, with children spawned during a step stepped the same pass; integer-millisecond fade curves with the stock fade-in and `lifeRate` arithmetic and a fade-driven scale; fragments following a `sync` trajectory that bounce off the caller's trace with the stock reflect and stop rules; deterministic back-to-front ordering; camera-facing billboards and view-aligned ribbons and bounded trails submitted through `Scene::add_poly`; and a wall-decal pool over polygons the caller clipped, with stock group eviction and integer end-of-life fade, plus the stock impact texture frame. No effect scripts, presets, sounds, world-surface clipping or server use. Contracts, deterministic-math and sync |
| `map-scripting` | SDK (sdk tier): server-only map orchestration over game-owned state, callbacks plus data with no interpreter. A build-time registry of the game's typed actions (named parameters with kinds, bounds and defaults), aliases and event names under a semantic schema version, exported as a versioned canonical JSON catalog for authoring tools; load-time compilation of entity-lump bindings (`targetname`, `target`, `scriptname`, `on_<event>`), an optional companion JSON file the game reads through `Vfs`, and game-built sequences into dense validated tables, with byte-offset diagnostics under Strict or Lenient policies; synchronous event routing with the stock use-targets self-skip and random pick, a recursion cap and per-emit budgets; exact integer-millisecond waits and randomness only from the caller's PRNG, with the stock wait arithmetic in `f32`; declared global and per-entity bounded registers with guards and forward-only branches; cooperative cursors under a per-tick step budget with `Done`/`Pending`/`Abort` outcomes, preemption policies and deferred detach. No VM, expressions, loops, string language or built-in actions; classnames, gametypes and every domain action are the game's. Contracts only (world-entities in tests only) |
| `pushcube-app` | Push-cube composition (app tier): registers the native constructors, names `fs_game` and packs; `host-web` composes it only behind its optional `push-cube` feature (`tools/build.sh --push-cube`, which also turns `legacy-qvm` off) |

A crate is created
**with its first slice, not before**.

## Tiers

Every crate is in one tier, named by its `tier` key in
`guardrails.toml`. The `[tier.*]` tables there are the dependency rules
below, and each crate's own `deps` list still names every edge it may
have.

| Tier | Holds | May depend on | Crates |
|---|---|---|---|
| contracts | Types every tier shares: the QVM ABI, the stock wire layout, the game contracts | contracts | `abi`, `contracts` |
| foundation | Stateless deterministic arithmetic every tier but contracts may share; not an engine capability, no contract status | nothing | `deterministic-math` |
| core | Engine mechanism, typed hosts, capability implementations, composition | contracts, foundation, core | `engine`, `formats`, `vfs`, `collision`, `netcode`, `audio`, `render`, `script`, `bots`, `cbot`, `server`, `client` |
| legacy | The QVM: interpreter, trap routing, QVM guest crates | contracts, foundation, core, legacy | `qvm`, `runtime`, the `guest/` crates, the generated guest trap bindings |
| sdk | Reusable mechanism over game-owned state, deletable, no game policy (below, "Engine and SDK") | contracts, foundation, sdk | `movement`, `sync`, `antilag`, `anim`, `world-entities`, `ui`, `vfx`, `map-scripting` |
| game | Native games | contracts, foundation, sdk, crates of its own game | `pushcube-server`, `pushcube-client`, `pushcube-shared` |
| app | Composition and embedding: the hosts, and the never-shipped runners and check shims | everything | `host-web`, `host-native`, `pushcube-app`, `harness/` runners and shims, `guest-runner` |

`tools/check-rust-guardrails.py source` enforces each rule below, and
`tools/tests` seeds a violation of each. An edge is any local Cargo
dependency (normal, build, dev or target-specific, renamed or not) and
also every entry of a crate's `deps` list, so a grant the tiers forbid
fails before a manifest uses it.

- `contracts` depends only on `contracts` (`contracts` names `abi` for the
  wire layout).
- `foundation` depends on no local crate, another foundation crate
  included, and `contracts` cannot depend on `foundation`: a contract
  never carries the arithmetic, so the leaf has no contract status.
  Like `contracts` it is not deletable; removing the `sdk` or `game`
  tier leaves it in place.
- `core` cannot depend on `legacy`, `sdk` or `game`.
- `sdk` cannot depend on `game` or `legacy`.
- A game crate names a `game` and a `side` (`server`, `client` or
  `shared`) in `guardrails.toml`; no other crate may. It cannot name
  another game's crates, and a game's server side cannot name its own
  client side, directly or through its own `shared` crates.
- `contracts`, `foundation`, `sdk` and `game` crates are `#![no_std]` plus `alloc` (no
  `extern crate` but `alloc` and `core`) and
  `#![forbid(unsafe_code)]`, have no `static` at all, immutable ones
  included, and resolve no crate in `[dependencies] nondeterministic`
  anywhere in their dependency graph, build and dev dependencies
  included. The `std` and `unsafe` policy flags cannot exempt them.
- `runtime` is legacy because it routes QVM traps and depends on
  `qvm`. The console, frame order and composition it also holds are
  core mechanism; they cannot be tagged core while they share a crate
  with the trap routing. `engine` is the core composition root: typed
  hosts and the `Composition` games register with. Core mechanism moves
  into it from `runtime` as each typed host needs it.
- QVM guests are legacy, not game: the QVM ABI needs `unsafe` and one
  interior-mutable state cell per guest (`guest/README.md`).

**Deletability.** The `deletability-game-tier-removed` CI job removes
every game-tier crate and any crate that names one non-optionally (the
app composition registers the game, so it goes too), drops their
workspace members and guardrail entries, builds the product from core
plus legacy, and runs QVM OpenArena's `boot` and `start-match` journeys
on it. A host may name a game composition only through an optional
dependency behind a cargo feature, as `host-web` names `pushcube-app`
behind `push-cube` and `sandbox-app` (`sandbox/app`, a workspace member
as `../sandbox/app`) behind `sandbox`; removal strips that feature and dependency from
the kept host instead of removing it. A game-tier crate lands with its
removal covered by that step in the same diff; a non-optional edge
from a host into the game tier removes the host in that job and the
product build there fails rather than shipping a tree that still has
a game.

**Deletability leg (b).** The `legacy-qvm` cargo feature (default
on in `runtime`, `host-web` and `host-native`, so the product is
unchanged) gates the QVM interpreter dependency, the qagame and
cgame+ui adapters with their legacy capability sets, and the VM
lifecycle registry. `runtime` forwards it to `engine`, where it
gates the client legacy mechanism: `engine::client::legacy`, the
trap-shaped `RetainedServices` methods (`cgame_trap`, `ui_trap`)
and guest hooks (`guest_call_hook`, `guest_trap_hook`,
`guest_load_hook`, `guest_free_hook`), and the adapter's module
bookkeeping on `ClientState`. `host-web` gates its legacy trap
bodies behind the same feature (file handles, `CG_CM_LOADMAP` and mark fragments,
PC parser including the botlib PC route, cinematics, math). Hosts
depend on `runtime` with `default-features = false` and forward the
feature.

Off, the build links none of that. CI proves it twice: `cargo tree`
for the legacy-off host graphs names no `idt3-qvm`, and
`tools/check-legacy-symbols.py` reads each legacy-off build's linker
map and module and fails on any client legacy trap body or hook
symbol, adapter or interpreter module path, or legacy-only string
(its positive control runs on the product, which links them all;
seeded faults in `tools/tests/test_legacy_symbols.py`). The
`deletability-legacy-removed` CI job builds core plus the native
proof (`tools/build.sh --push-cube`, legacy off) and passes the
push-cube boot, push and shell-session-shell scenarios, and builds
the no-game variant (`tools/build.sh --no-game`: legacy off, nothing
composed) whose boot scenario checks the `no game registered` log
line. A composition with both constructors `None` is legal; a server
spawn then faults with that message.

Not gated: the server side's core mechanism the qagame adapter
reaches (`engine::server::legacy`: drops, bot seats, guest scope) and
the `engine::guest` memory views are compiled legacy-off but
dead-stripped from the link (nothing reaches them without the
adapter). The botlib raw trap dispatch (`bots::dispatch`, behind
`Engine::bot_trap` and the other `Engine::bot_*` methods) is linked
legacy-off, kept alive by the `Engine` vtable; it is reachable only
from the qagame adapter's botlib traps, since native games cannot
name engine types. Gating the `Engine` bot methods is the server-side
cutover that removes it. The `vm/cgame.qvm` and `vm/ui.qvm` names also
stay: the sv_pure protocol checksums the packs holding them.

## Engine and SDK

The engine promise is: bring a game, and the engine gives you a
running, networked, rendered world. The engine is effectively a
hardware abstraction layer plus coordination. The abstraction half
owns the platform: devices, input, audio output, the filesystem,
and the embedding surface. The coordination half owns the frame
loop and lifecycle, the loaded map and collision world, entity-state
replication, and the client shell and session phases. Engine
capabilities reach game code only through the contracts tier's
traits, and those traits are permanent surface: games build on
them, and the legacy adapter must satisfy them, so an engine
mistake is a one-way door.

The SDK promise is: bring your own game design, and the SDK gives
you proven mechanism you would otherwise rewrite. An SDK crate is
reusable mechanism over game-owned state, for example movement
primitives such as capsule sweeps, ground detection, and
parameterized friction and acceleration, or animation clip sampling
and blending. It owns nothing, runs only when the game calls it,
and a game may delete or replace it without the engine noticing.
SDK code has no contract status and can change or fork per game.
The `sdk` tier holds `movement`, `sync`, `antilag`, `anim`, `world-entities`, `ui`, `vfx` and `map-scripting`. SDK crates are deterministic like
`contracts` and `game` (no_std plus alloc, no unsafe, no statics,
nothing nondeterministic in their graph), take plain descriptive
names with no `idt3-` prefix, and are not linked into the product
until a game names them. Each is extracted from mechanism that
several existing id Tech 3 games share under different policies,
never from one game's design with the names filed off. Game rules
are never SDK content. Whether a
character may double jump or jump while crouched is policy the
game decides before calling any primitive; the SDK applies
impulses and integrates state the game hands it, and it never sees
input devices.

The litmus for engine versus SDK is not world awareness. It is
four questions. Authority: does this need one canonical version
that multiple consumers must agree on? Lifecycle: must it be
loaded, stepped, or shut down in coordination with the frame, the
map, or the connection? Optionality: can a game delete it
entirely and still be a complete game on this engine? State
ownership: whose memory does it live in, and whose bug is it if
that state is stale? Engine answers are canonical, coordinated,
non-optional, and engine-owned. SDK answers are per-game,
game-scheduled, deletable, and game-owned. Some things are also
simply so concretely fundamental regardless of the game that they
are baked in, and that is a legitimate engine argument on its
own, stated as such rather than dressed as a derivation.

Collision is the edge case that shows why the litmus is ownership
rather than subject matter. The trace math could be library code,
but the engine owns the loaded world, the broadphase, and which
entities are solid, and the server, client prediction, and bots
must all trace against the same world instance, so collision is
an engine capability exposed through the contracts. Movement
looks similar because client and server both need it, but they
need the same code, not the same state instance: each side runs
the primitives over its own character state, so movement stays
SDK-shaped. The same computation can change homes when its
ownership changes; a pathfinding query over game-owned data is
SDK-shaped until multiple consumers must agree on its results.

Shared arithmetic is neither. A correctly rounded square root or a
deterministic sine has no owner, no lifecycle and no state, so it is
not an engine capability, and core must be able to use it, so it
cannot be SDK. It is the foundation tier: a leaf under both that
every tier but contracts may name. Deterministic arithmetic is not a
licence to replace observable approximations: a legacy fast inverse
square root whose error players or guests can see stays where it is
until a slice proves the change.

A game's internal architecture is its own business. The engine
knows entity states, the common replicated wire shape it snapshots
and sends, and it knows nothing about game entities, their
composition, or their logic. A game may organize itself as an
ECS internally, with its own component storage and systems; a
system is game-tier scheduling and iteration over the game's own
data, while an SDK is a mechanism library those systems call, and
the two are different concepts. When the game calls down into an
SDK it passes the sub-fields the mechanism needs, such as an
animator struct composed into an entity, and no trait is required,
because the game knows its own types. Traits are needed only where
the engine holds things of unknown type and calls back into them,
which is what the contracts tier is for.

## Dependency direction

```
host-web, host-native -> runtime -> every system
audio, server -> abi, formats
collision, render -> formats
client, netcode, qvm -> abi
bots, runtime -> script (depends on nothing)
cbot -> nothing (runtime names cbot; no cbot -> collision edge)
contracts -> abi
deterministic-math -> nothing (foundation tier)
engine -> contracts, server (runtime -> engine)
pushcube-server, pushcube-client -> contracts, pushcube-shared (game tier; server cannot name client)
pushcube-shared -> contracts (game tier, side shared)
movement -> contracts, deterministic-math (sdk tier)
sync -> contracts, deterministic-math (sdk tier)
antilag -> contracts, deterministic-math (sdk tier)
anim -> contracts, deterministic-math (sdk tier)
world-entities -> contracts, deterministic-math, sync (sdk tier; movers emit sync trajectories)
ui -> contracts (sdk tier)
vfx -> contracts, deterministic-math, sync (sdk tier; fragments follow sync trajectories)
map-scripting -> contracts (sdk tier, server only; world-entities as a dev-dependency for the consumer test)
pushcube-app -> engine, pushcube-server, pushcube-client (composition only)
host-web -> pushcube-app (optional, feature push-cube only; default product does not link the game)
runtime -> qvm (optional, feature legacy-qvm only, default on; hosts forward it)
```

- `abi` depends on nothing; `contracts` only on `abi`.
- `engine` is the typed host, not a system: it may name systems as its
  capability implementations need them. Games never name it.
- A system may depend on `abi` and `formats`. Only three edges go from one
  system to another: `server -> collision`, `server -> netcode`, and
  `client -> netcode`. A fourth is an architecture change, not a detail of
  a slice.
- Everything else goes through `runtime`. For example, `vfs` reads a file
  and `runtime` passes the bytes to `collision`, which never learns what a
  filesystem is.
- Every crate is `#![no_std]` plus `alloc`, except `host-native`.
  Clocks, files, and threads are then unavailable rather
  than merely discouraged.
- Every crate is `#![forbid(unsafe_code)]` except the exemptions
  declared in `guardrails.toml` (`unsafe = true`: host-web,
  guest crates, and check shims).

## Interfaces

Checked in review of each slice.

- **Plain structs and methods; data in, data out.** C structures and
  function boundaries are not the template.
- **Time and randomness are inputs.** The engine is stepped through
  `Engine::step(FrameInput) -> FrameOutput`. `FrameInput` carries the
  clock, events, received datagrams, and completed fetches. The harness
  and the browser call the same function.
- **Errors are `Result`.** A system reports what went wrong. Only `runtime`
  decides whether that drops the connection or is fatal.
- **No trait with a single implementation.** The `contracts` traits are
  the exception: contracts cannot name core types, so the capability
  contexts the typed host implements are traits there.
- **No event bus.** Frame order is written out in `runtime::step`, where it
  can be read and tested.
- **Shared entities live in guest memory.** The guest owns them, so they
  are read and written through typed accessors that copy fields by offset.
  No reference into guest memory is held.
- **Engine-private entity data is a dense array** indexed by
  `abi::EntityNum`. Capacity is a runtime value, default 1024; it is never
  a constant array size. The stock protocol and stock guests stay at 1024
  unless more is negotiated.
- **Extensions go through one query trap** that maps a capability name to a
  trap number and reports unknown names as unsupported. Its number, and
  those it returns, are outside the stock ranges. Before defining it, check
  Quake3e's `trap_GetValue` convention and share that if it fits. No
  extension ships before that check is done.

## Storage

- **No ECS, generational arena, or slotmap crate.** The guest and the
  protocol already number entities, clients, models and sounds, and reuse
  of a number is observable. A second identity on top has to be kept in
  step with the first and gains nothing. `guardrails.toml` bans the known
  crates; writing one by hand is for review to catch.
- **What the protocol numbers is indexed by that number**: a dense array
  and a checked index type, such as `abi::EntityNum`.
- **Assets are append-only vectors, cleared on map change.** A handle is a
  position in the vector. Nothing is freed on its own, so no handle goes
  stale within a map.
- **A generic container needs two existing users.** Until the second one
  exists, use `Vec` or write the concrete type.
