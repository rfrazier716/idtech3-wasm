# Behavior tree: strangler-fig map for the Rust rewrite

This document is the steering contract for replacing the C engine
with Rust. It maps the engine as a tree of **behaviors** (jobs to
be done), not as a list of C files or functions. Each behavior can
be substituted independently behind a thin binder interface, and
each substitution is validated against the event ledger
(see [harness.md](harness.md)) before the next one starts.

Existing documentation covers pieces of this (citations at the
bottom), but none of it is organized as substitution units with
observable-state contracts, so this tree is ours. Read the cited
material for depth; use this document for scope and order.

## Agent steering rules (read first, non-negotiable)

These rules exist because the default failure mode of an LLM
rewrite is a 1:1 transliteration: same functions, same structs,
same globals, now in Rust, with none of the design benefit.

1. **Behavior by behavior, never function by function.** Your unit
   of work is one node of the tree below. If your diff reads as
   "ported `cm_trace.c` to `cm_trace.rs`", stop and re-scope.
2. **The C code is a spec, not a template.** Read it to learn what
   correct behavior is: edge cases, ordering, tolerances, quirks
   players depend on. Do not mirror its structure, naming, memory
   layout, or control flow unless you can argue that structure is
   itself the behavior.
3. **No 1:1 port.** A substitution that preserves C data models
   (fixed entity arrays, hunk allocation, global mutable state,
   struct-of-everything) has failed even if tests pass. The point
   of the rewrite is design freedom; spend it.
4. **Design freedom in Rust.** ECS, plain structs, data-oriented
   arrays, actor-per-system: all allowed. The engine is *not*
   required to be ECS (Quake 3 itself is a fixed entity array with
   game logic walking it, not an ECS), and it is not required to
   match any other layout. Internal storage is invisible to the
   harness by design.
5. **The ledger is the contract.** Equivalence is semantic, per
   harness.md: exact trap traces at the VM boundary, semantic
   state snapshots with tolerance for simulation, perceptual
   screenshot diffs for rendering, decoded-state comparison for
   protocol. No structural checksums. If it passes the ledger,
   the internal design is yours.
6. **Thin binder, explicit boundary.** Each substitution plugs in
   through the binder interface named in its section: inputs in,
   observable outputs out, nothing else shared. No reaching into
   C globals from Rust, no exposing Rust internals to C beyond the
   binder. If the binder needs to grow, that is a design decision
   to surface, not a detail to smuggle.
7. **Validate each substitution before the next.** Every phase
   ends playable and harness-green. A substitution is done when
   the ledger replay, demo goldens, and smoke tests pass with the
   new implementation *and* the old one is deleted, not when the
   new code compiles.
8. **Quirks are behavior.** Strafe-jumping, pmove rounding, trace
   epsilon behavior, snapshot delta quirks: if players or content
   packs can observe it, it is in the contract until explicitly
   renegotiated. "Fixing" an observable quirk silently is a
   regression.
9. **Extensions are opt-in and negotiated.** New capability
   (more entities, physics, skeletal models) enters through
   capability query, never by breaking the stock trap ABI. Old
   packs run on the new engine; that direction of compatibility
   is one-way and absolute.

## The tree

```
idtech3-wasm engine (host process; browser/Wasm today, Rust native target)
|
|-- Platform / input / event pump        [sys, sdl, web]
|     window, canvas, keyboard/mouse/gamepad, clock, sysEvent queue
|
|-- Filesystem / pk3 virtual FS          [qcommon/files.c]
|     search paths, pk3 (zip) mounting, pure-server checksums,
|     lazy fetch-on-demand asset loading
|
|-- QVM runtime (interpreter)            [qcommon/vm*.c]
|     loads bytecode, masked memory, trap dispatch
|     |
|     |-- game QVM   (server-side, authoritative rules/entities)
|     |-- cgame QVM  (client-side, prediction/HUD/effects)
|     |-- ui QVM     (menus, server browser, settings)
|
|-- Server simulation                    [server/, game via traps]
|     fixed-tick world step, entity lifecycle, client management
|
|-- Client prediction + interpolation    [client/, cgame via traps]
|     usercmd generation, pmove replay, snapshot interpolation
|
|-- Snapshot netcode                     [qcommon/net_chan, msg, huffman]
|     delta snapshots vs acked baseline, reliable commands,
|     datagram transport (UDP / WebRTC DataChannel)
|
|-- BSP collision / trace                [qcommon/cm_*]
|     brush/patch collision model, swept-box traces, PVS/PHS
|
|-- Renderer (scene submission)          [renderergl2, renderercommon]
|     cgame submits scene via traps; engine culls, sorts shader
|     stages, draws BSP world + MD3 models + 2D
|
|-- Sound                                [client/snd_*, OpenAL/SDL]
|     registered sounds, spatialized playback, music streaming
|
|-- Botlib / AAS                         [botlib/]
|     area awareness graph, routing, goal/move/weapon AI;
|     game QVM drives it through bot traps
|
|-- UI / menu host services              [client/cl_ui, q3_ui via traps]
|     cvars, server list, config, 2D drawing for the ui QVM
|
`-- Demo / ledger                        [client/cl_main demo, harness/]
      demo record/playback, event ledger record/replay/step
```

The three QVMs are guests, not engine subsystems: the engine
never contains gameplay rules. `game` decides what exists and
what the rules are, `cgame` decides what the local player sees
and predicts, `ui` decides menus. Everything else in the tree is
a host service those guests consume through traps. That split is
why a new shooter is a new pk3, and why the Rust rewrite only has
to preserve the trap ABI, not the gameplay code.

Same tree as a diagram (renders on GitHub):

```mermaid
flowchart TD
    E["idtech3-wasm engine<br/>host process, Wasm today, Rust target"]
    subgraph HOST["Host services, substitution units"]
        P["1. Platform / input / event pump"]
        F["2. Filesystem / pk3 virtual FS"]
        Q["3. QVM runtime, interpreter"]
        S["4. Server simulation host"]
        C["5. Client prediction + interpolation host"]
        N["6. Snapshot netcode"]
        B["7. BSP collision / trace"]
        R["8. Renderer, scene submission"]
        SO["9. Sound"]
        BOT["10. Botlib / AAS"]
        UIH["11. UI / menu host services"]
        D["12. Demo / ledger, the validator"]
    end
    subgraph GUESTS["QVM guests, content packs, never rewritten"]
        G["game QVM<br/>authoritative rules + entities"]
        CG["cgame QVM<br/>prediction, HUD, effects"]
        UI["ui QVM<br/>menus, settings"]
    end
    E --> HOST
    Q --> G
    Q --> CG
    Q --> UI
    G -. "traps" .-> S
    G -. "traps" .-> B
    G -. "bot traps" .-> BOT
    CG -. "traps" .-> C
    CG -. "scene submission" .-> R
    CG -. "sound traps" .-> SO
    UI -. "traps" .-> UIH
    S <--> N
    N <--> C
    D -. "records / replays / diffs" .-> E
    classDef validator fill:#1f6f43,color:#fff
    class D validator
```

Substitution order, narrow boundaries first, entangled last:

```mermaid
flowchart LR
    A["1 QVM interpreter"] --> B2["2 Filesystem / pk3"] --> C2["3 Sound"] --> D2["4 BSP collision"] --> E2["5 Platform / input"] --> F2["6 Renderer slices"] --> G2["7 Botlib / AAS"] --> H2["8 Server host"] --> I2["9 Prediction host"] --> J2["10 Snapshot netcode"]
    UI2["UI host rides with renderer + filesystem"]
    F2 -.-> UI2
```

Shared movement code (`bg_pmove` and friends) is compiled into
both `game` and `cgame` QVMs; it is guest code, not engine code.
The engine's job is to make prediction *possible* (usercmds,
snapshots, collision traces), not to implement movement itself.

## Substitution order and risk

Order follows boundary cleanliness: narrow, well-specified,
easily ledgered behaviors first; entangled, observable-everywhere
behaviors last. This matches plan.md Phase 2.

| # | Behavior | Risk | Why here |
|---|----------|------|----------|
| 1 | QVM interpreter | Low | Pure function of bytecode + trap returns; exact-trace equivalence; standalone testable |
| 2 | Filesystem / pk3 | Low | Deterministic lookup semantics; no timing; unblocks lazy loading |
| 3 | Sound | Low | Output-only; ledger checks event sequence, not audio rendering |
| 4 | BSP collision / trace | Medium | Pure queries, but float/epsilon quirks are gameplay-visible |
| 5 | Platform / input / event pump | Medium | Small surface, but timing/clock virtualization must be right |
| 6 | Renderer, in slices | High | Largest surface; perceptual equivalence only; shader-stage semantics are content-visible |
| 7 | Botlib / AAS | High | Big, stateful, fuzzy behavior; equivalence is statistical, not exact |
| 8 | Server simulation host | High | Owns tick order and entity lifecycle glue around the game QVM |
| 9 | Client prediction host | High | Timing-sensitive; errors are feel-visible |
| 10 | Snapshot netcode | Highest | Wire-visible; fork only when we control both ends |
| — | Demo / ledger | n/a | The validator itself; built first, never substituted away |
| — | UI / menu host services | Medium | Rides along with renderer 2D + filesystem; substitute with those |

## Behaviors

### 1. Platform / input / event pump

- **Contract:** Owns the host loop. Every input (keyboard, mouse,
  gamepad, resize, focus, datagram arrival) becomes a timestamped
  event in one queue, consumed in order. Provides a monotonic
  clock the engine can virtualize for replay. In the browser:
  canvas, pointer lock, WebGL/WebGPU context lifecycle.
- **Observable state:** The event stream itself (type, payload,
  timestamp) is ledger input. Frame pacing and clock reads are
  recorded so replay is deterministic.
- **Thin binder:** `poll_events() -> [Event]`, `now() -> Time`,
  `present()`, resize/focus callbacks. Rust side owns the loop;
  nothing above this layer touches the DOM or SDL.
- **C reference:** `engine/code/sys/`, `engine/code/sdl/`,
  `engine/code/web/`, event queue in `engine/code/qcommon/`.
- **Order/risk:** #5, medium. Small, but get clock virtualization
  wrong and every replay above it drifts.

### 2. Filesystem / pk3 virtual FS

- **Contract:** Layered search paths (base game, mod dir, pk3s in
  load order, later overrides earlier), zip-backed pk3 mounting,
  pure-server checksum enforcement, write path for configs/saves/
  screenshots. Target design: assets live in browser storage
  (IndexedDB) and are fetched on demand, not preloaded wholesale;
  the harness uses a minimal pack instead.
- **Observable state:** Path resolution results (which pk3/file
  wins), file contents by hash, directory listings, pure-check
  accept/reject. All deterministic; ledger compares resolutions,
  not internal cache layout.
- **Thin binder:** `read(path) -> Option<Bytes>`,
  `list(dir, ext) -> [Path]`, `exists(path)`, `write(path, bytes)`
  to the writable layer, mount/unmount pack. Async fetch hides
  behind a readiness signal; guests still see synchronous reads
  of mounted content.
- **C reference:** `engine/code/qcommon/files.c`, `unzip.c`,
  `ioapi.c`.
- **Order/risk:** #2, low. Pure lookup semantics; the lazy-loading
  redesign is the actual prize, not the port.

### 3. QVM runtime (interpreter)

- **Contract:** Load `.qvm` bytecode (game/cgame/ui), execute it
  in masked memory with no host access except numbered trap
  calls, dispatch `vmMain(command, ...)` entries from the engine.
  Floats cross the trap boundary bit-cast through integers.
  Interpretation only in Wasm (no JIT); performance is adequate
  because guest code is game logic, not rendering.
- **Observable state:** Exact trap trace: call sequence, arguments,
  returns, given identical bytecode and trap return values. This
  is the strictest equivalence layer in the harness.
- **Thin binder:** `load(bytes, trap_handler) -> Module`,
  `call(command, args) -> i32`, trap handler is a single
  `fn(trap_id, args) -> i32` per module. Memory masking is
  internal; the binder never exposes raw guest pointers.
- **C reference:** `engine/code/qcommon/vm.c`,
  `vm_interpreted.c`, `vm_local.h`; guest-side trap wrappers in
  `engine/code/game/g_syscalls.c`, `cgame/cg_syscalls.c`,
  `q3_ui/ui_syscalls.c`; ABI enums in the `*_public.h` headers.
- **Order/risk:** #1, low. Best-specified boundary in the engine;
  prototype standalone before integrating. AOT QVM-to-Wasm and
  Wasm side modules are later escape hatches, not Phase 2 work.

### 4. Server simulation (host side)

- **Contract:** Fixed-tick authoritative world. Owns client slots,
  entity state array presented to the game QVM, tick ordering
  (think, move, touch, snapshot), configstrings, server commands.
  Game rules live in the game QVM; the host is the stage manager.
- **Observable state:** Semantic snapshot per tick: entities by
  stable ID with position/velocity/health/team/weapon/score,
  game time, configstring changes, reliable commands issued.
  Discrete fields exact, continuous within tolerance.
- **Thin binder:** `step(usercmds, dt) -> SnapshotDelta`,
  `add_client/remove_client`, `set_configstring`, entity state
  projection query for the ledger. Internal entity storage is
  free-form (see steering rule 4); only the projection is fixed.
- **C reference:** `engine/code/server/` (host), `engine/code/game/`
  (guest rules, reference only).
- **Order/risk:** #8, high. Tick-order and lifecycle glue is where
  subtle behavioral drift hides; do it after collision and VM are
  already trusted.

### 5. Client prediction + interpolation (host side)

- **Contract:** Generate usercmds from input at frame rate, send
  them, receive snapshots, replay unacknowledged usercmds through
  the same movement code the server runs (inside cgame), correct
  on divergence, interpolate remote entities between snapshots.
- **Observable state:** Predicted local player state per frame vs
  server-confirmed state (correction magnitude), interpolated
  remote entity transforms at render time, usercmd stream.
- **Thin binder:** `push_input(cmd)`, `on_snapshot(snap)`,
  `predicted_state() -> PlayerState`, `sample_entities(t)`.
  Movement math itself stays in the guest; the binder moves
  commands and states, not physics.
- **C reference:** `engine/code/client/` (host),
  `engine/code/cgame/` (guest prediction/HUD, reference only).
- **Order/risk:** #9, high. Errors here are feel: rubber-banding,
  input lag. Ledger must include latency/loss scenarios, not just
  clean loopback.

### 6. Snapshot netcode

- **Contract:** Unreliable datagrams; server sends delta snapshots
  against the last baseline the client acknowledged, Huffman-coded,
  with reliable commands piggybacked until acked. Lost packets
  never stall the game. Transport is a callback: UDP natively,
  unordered/unreliable WebRTC DataChannel in the portal.
- **Observable state:** Decoded snapshot stream (entity states,
  player state, server time, reliable commands) — semantic
  comparison, so the wire format may fork once both ends are
  ours. Packet-level traces are recorded for isolated tests.
- **Thin binder:** `send_datagram(bytes)`, `on_datagram(bytes)`,
  `encode_snapshot(baseline, current)`, `decode_snapshot(...)`.
  The engine core must not know whether bytes ride UDP or WebRTC.
- **C reference:** `engine/code/qcommon/net_chan.c`, `msg.c`,
  `huffman.c`, `net_ip.c`; snapshot build/parse in
  `engine/code/server/` and `engine/code/client/`.
- **Order/risk:** #10, highest, last. Wire-visible and
  interoperability-bound until the Rust engine owns both ends;
  mock it in the harness by replaying recorded packet streams
  rather than carving it out of the C engine early.

### 7. BSP collision / trace

- **Contract:** Load the collision model from the BSP (brushes,
  patches, submodels), answer swept-box trace queries (fraction,
  end position, plane, contents, entity hit), point-contents
  queries, PVS/PHS visibility for snapshot culling.
- **Observable state:** Trace results for a corpus of queries
  (start/end/mins/maxs/mask) against real maps: fraction and
  endpos within tight tolerance, contents/flags exact. This is
  directly unit-ledgerable without a running game.
- **Thin binder:** `load_map(bytes)`, `trace(...) -> TraceResult`,
  `point_contents(p) -> Contents`, `in_pvs(a, b) -> bool`.
  Acceleration structure (BSP walk, BVH, grid) is internal.
- **C reference:** `engine/code/qcommon/cm_load.c`, `cm_trace.c`,
  `cm_patch.c`, `cm_test.c`, `cm_public.h`.
- **Order/risk:** #4, medium. Pure queries, but epsilon and
  rounding behavior is movement-feel; the query corpus must
  include the ugly cases (patch seams, bevels, tiny steps).

### 8. Renderer (scene submission)

- **Contract:** Guests submit a scene per frame via traps (ref
  entities, polys, lights, fog); engine owns BSP world rendering,
  MD3 model animation, shader-script material stages, sorting,
  and the actual GPU work. 2D drawing (HUD, menus, console) is
  the same path. Fixed-function material semantics are
  content-visible: shader scripts in packs must keep meaning
  what they mean.
- **Observable state:** Perceptual screenshot diffs at fixed
  cameras/timestamps (demo goldens, map corpus), plus scene
  submission traces when isolating guest-vs-engine faults.
  Pixel equality is explicitly not required.
- **Thin binder:** `register_shader/model/skin(name) -> Handle`,
  `begin_scene(view)`, `add_entity/add_poly/add_light(...)`,
  `render_scene()`, `draw_2d(...)`. Backend (WebGL2 now, wgpu/
  WebGPU target) hides behind this; guests never see GPU API.
- **C reference:** `engine/code/renderergl2/`,
  `engine/code/renderercommon/`; guest submission in
  `engine/code/cgame/`.
- **Order/risk:** #6, high, in slices (2D first, then BSP world,
  then models, then shader stages). Largest surface in the
  engine; perceptual equivalence means the map/shader corpus is
  the real spec, so grow it before substituting.

### 9. Sound

- **Contract:** Register sounds by name, play spatialized one-shots
  on entities/channels, loopers, local (non-spatial) sounds,
  background music streaming. Browsers require a user gesture
  before audio output; the harness never needs audible output.
- **Observable state:** Sound event sequence from trap calls:
  timestamp, entity, channel, resolved filename, volume. Whether
  SDL/WebAudio renders it is a separate thin test. A muted or
  dummy audio context in the harness is correct, not a gap.
- **Thin binder:** `register(name) -> Handle`,
  `start(entity, channel, handle, volume)`, `start_local(...)`,
  `start_background(track)`, listener position/orientation update.
- **C reference:** `engine/code/client/snd_*.c`; guest calls via
  `trap_S_*` in `engine/code/cgame/cg_syscalls.c`.
- **Order/risk:** #3, low. Output-only, event-ledgered, no state
  feeds back into simulation.

### 10. Botlib / AAS

- **Contract:** Precompiled `.aas` area graph per map (convex
  areas, reachabilities: walk/jump/swim/teleport/rocket-jump,
  clusters/portals for hierarchical routing). Botlib provides
  routing, goal selection, movement, weapon choice, chat; the
  game QVM drives bots through bot traps and turns decisions
  into usercmds. Bots are fake clients, not a separate sim.
- **Observable state:** Bot usercmd streams and resulting entity
  trajectories over a match; goal choices at decision points.
  Equivalence is behavioral/statistical (does the bot navigate,
  fight, score comparably), not exact-trace: small float
  differences legitimately change decisions.
- **Thin binder:** `load_map(aas_bytes)`,
  `route(from, to, travel_flags) -> [Reachability]`,
  `bot_think(bot_id, world_view) -> UserCmd`. World view is a
  projection, not pointers into server state.
- **C reference:** `engine/code/botlib/` (AAS in `be_aas_*.c`,
  AI in `be_ai_*.c`, interface in `be_interface.c`); guest driver
  in `engine/code/game/ai_*.c`.
- **Order/risk:** #7, high. Large and fuzzy; substitute only
  with a bot-match harness scenario that can tell "different but
  competent" from "broken". A navmesh-style redesign is allowed
  if it consumes existing `.aas` data or regenerates equivalent
  graphs from BSP.

### 11. UI / menu host services

- **Contract:** Host services for the ui QVM: cvar access, config
  read/write, server browser data, key bindings, 2D drawing,
  demo playback control. Menu layout/logic is guest code.
- **Observable state:** Menu screenshots (perceptual), cvar/config
  state after scripted navigation, server list contents given
  recorded master-server responses.
- **Thin binder:** `cvar_get/set`, `draw_2d` (shared with
  renderer), `server_list() -> [ServerInfo]`, key event delivery.
- **C reference:** `engine/code/client/cl_ui.c`,
  `engine/code/q3_ui/` and `engine/code/ui/` (guest, reference).
- **Order/risk:** Medium, no separate slot: substitute alongside
  renderer 2D and filesystem, which it is mostly a client of.

### 12. Demo / ledger

- **Contract:** Record and replay. Demos record the snapshot
  stream; the ledger generalizes to input events, usercmds,
  packets both directions, trap traces, RNG seeds, virtualized
  clock. Replay is stepped frame-by-frame with screenshot +
  semantic state sampled every N frames (default 30), divergence
  bisected by stepping.
- **Observable state:** This *is* the observation layer; its own
  correctness criterion is that the stock engine replaying its
  own ledger reproduces its own goldens.
- **Thin binder:** `record(event)`, `step() -> FrameResult`,
  `sample_state() -> SemanticSnapshot`, `screenshot() -> Image`.
  Every other behavior exposes its projection through here.
- **C reference:** demo code in `engine/code/client/`;
  our implementation in `harness/`, spec in harness.md.
- **Order/risk:** Built first, hardened continuously, never
  substituted away. First full ledger should come from a real
  ~10-minute multiplayer match to catch edge cases synthetic
  scenarios miss.

## What "done" means for a substitution

1. Binder interface implemented in Rust; C implementation deleted
   (or reduced to a shim that calls the binder).
2. Ledger replay green: trap traces exact where applicable,
   semantic state within tolerance, screenshots perceptually
   matching, at the 30-frame sample cadence. Paths the seeded demo
   does not exercise are covered by the slice's own oracle
   (harness.md, "Slice oracles").
3. Demo goldens + map corpus + smoke tests green in CI, headless.
4. Playable: a human can open the page and play a bot match.
5. No assets committed; asset guard passes.
6. The diff does not read as a transliteration. If a reviewer can
   map Rust functions to C functions one-to-one, it goes back.

## References

Existing documentation we build on (depth reading, not scope):

- Fabien Sanglard, Quake 3 source code review: architecture,
  renderer, network model, virtual machines, bot AI. The best
  single overview; note it describes the 1999/2005 codebase, not
  ioquake3's later changes.
  <https://mirror.xordust.com/fabiensanglard.net/quake3/index.php.html>
  and his raw notes <https://fabiensanglard.net/quake3/q3_notes.txt>
- ioquake3 project docs: player/sysadmin guides, build and
  Emscripten notes in the repo README (`engine/README.md`).
  <https://ioquake3.org/help/sys-admin-guide/>
- QVM/trap mechanics: module architecture, `vmMain` dispatch,
  `trap_*` syscall interface.
  <https://deepwiki.com/clover-moe/mint-arena/3-game-module-architecture>
  <https://deepwiki.com/openarena/engine/4.3-system-call-interface>
  <https://deepwiki.com/mykxc/Quake-III-Arena/2.1-qvm-runtime:-interpreter-jit-and-syscall-interface>
- Botlib/AAS: area graph, reachabilities, routing, AI layers.
  <https://deepwiki.com/fabiensanglard/Quake-III-Arena/4-bot-library-(botlib)>
  <https://deepwiki.com/fabiensanglard/Quake-III-Arena/4.1-area-awareness-system-(aas)>
  <https://deepwiki.com/kennyalive/Quake-III-Arena-Kenny-Edition/5.4-bot-ai-system>
- Client prediction and snapshot parsing.
  <https://deepwiki.com/mykxc/Quake-III-Arena/3.2-client:-input-prediction-and-network-parsing>
- Shared game logic (`bg_*`) compiled into both game and cgame.
  <https://deepwiki.com/ec-/baseq3a/6.2-shared-game-logic-(bg_*)>
- ioquake3 structure diagram (component wiring overview).
  <https://gitdiagram.com/ioquake/ioq3>

DeepWiki pages are generated from source and useful for
orientation; verify claims against `engine/code/` before relying
on them. Where this document and the C code disagree about
behavior, the C code wins and this document gets fixed.
