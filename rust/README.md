# rust

The Rust engine. It replaces the C engine subsystem by subsystem;
steering rules are in [AGENTS.md](../AGENTS.md), subsystem contracts
in [docs/architecture.md](../docs/architecture.md), and rules for
crossing into C in [binder/README.md](../binder/README.md).

```bash
cd rust
cargo test                                             # native
cargo build --release --target wasm32-unknown-unknown
```

`rust-toolchain.toml` is a symlink to the binder's, so there is one compiler
pin. The tests compare constants and tables with the C sources under
`engine/`.

`tools/check-rust-guardrails.py` checks the rules below that can be
checked mechanically; its docstring is the complete mode and policy
list. Policy files:

- `guardrails.toml`: crates, allowed dependencies, banned crates, exemptions.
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
| `math` | Deterministic float math shared by the engine and SDK games: the one home for the transcendentals `core` does not provide |
| `sdk-types` | Shared SDK contract types: `ModuleFault`, the cooperative `HostStep::Nested` protocol, `ModuleSpec` registration, typed handles |
| `game-api` | Game module and host contract for single-binary SDK games, including the `WorldEntities` split |
| `cgame-api` | Cgame module and host contract; the cgame sees snapshots and host queries, never server state |
| `ui-api` | UI module and host contract; legacy CD-key, PunkBuster, and server-browser string protocols stay in the QVM adapter |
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
| `runtime` | Frame order, trap routing, cvars, console, and the QVM adapters behind the Tier 0 module traits |
| `engine` | Target-neutral composition: subsystems and guest services composed behind the host contract values, asset overlay and module registration |
| `host-web` | Browser host shim: wasm exports, GL imports, and heap over the engine composition |
| `host-native` | Native host adapters: standalone UDP transport and headless running |
| `movement` | Shared player movement for SDK games (Tier 1 shared): one core the game and the predicting cgame both run, over the deterministic math crate |
| `pushcube-shared` | Push-cube constants the three modules agree on (Tier 1 shared) |
| `pushcube-game` | Push-cube game module as a safe Rust SDK crate (Tier 1 game): `NativeWorld` split from private state, cube-push slide hook |
| `pushcube-cgame` | Push-cube cgame module as a safe Rust SDK crate (Tier 1 cgame): snapshots only, naive prediction, scene submission and HUD |
| `pushcube-ui` | Push-cube UI scaffold as a safe Rust SDK crate (Tier 1 UI) |
| `range-shared` | Target-range values and the dummy hit-box derivation (Tier 1 shared): boxes from entity state plus time, the one function game and cgame both run |
| `range-game` | Target-range game module (Tier 1 game): scripted dummies whose bodies are posed and linked every frame, a crate with no hit boxes, hitscan over `trace_hits` with the multi-hit policy |
| `range-cgame` | Target-range cgame module (Tier 1 cgame): draws hit boxes and hull outlines with `add_poly`, names the part hit |
| `template-game` | Template SDK game module (Tier 1 game): copy this crate to start a game; entity manifest beside it |
| `apps/pushcube` | Push-cube SDK app (Tier 3, wiring only): registers the native modules in a `ModuleSpec`, names the asset-only pk3 overlay, carries the recording-host parity tests; the `range` feature makes the wasm entry compose the target range instead, whose tests drive it over a real server |

The binder is a separate package in `binder/`, outside this workspace,
because it has its own target and build profile. A crate is created
**with its first slice, not before**.

## Dependency direction

```
host-web, host-native -> engine -> runtime -> every system, sdk-types and the module APIs
audio -> abi, formats, math
server -> abi, formats, math, game-api
collision, render -> formats, math
client -> abi, math
netcode, qvm -> abi
bots, runtime -> script (depends on nothing)
cbot -> nothing (runtime names cbot; no cbot -> collision edge)
```

- `abi` depends on nothing.
- A system may depend on `abi`, `formats`, and the Tier 0 contract
  crates (`math`, and `game-api` for the server world split). Only three
  edges go from one system to another: `server -> collision`,
  `server -> netcode`, and `client -> netcode`. A fourth is an
  architecture change, not a detail of a slice.
- Everything else goes through `runtime`. For example, `vfs` reads a file
  and `runtime` passes the bytes to `collision`, which never learns what a
  filesystem is.
- Every crate is `#![no_std]` plus `alloc`, except `runtime`, the hosts,
  and `binder`. Clocks, files, and threads are then unavailable rather
  than merely discouraged.
- Every crate is `#![forbid(unsafe_code)]` except the exemptions
  declared in `guardrails.toml` (`unsafe = true`: binder, host-web, engine for the one botlib guest-aliasing slice,
  legacy guest crates, and check shims).

### SDK tiers

Single-binary SDK games are safe Rust crates linked into the engine
binary, registered by non-capturing constructor function pointers in a
`ModuleSpec`. The boundary is a compile-time contract, not a sandbox:
crate discipline keeps the modules apart, and untrusted code belongs in
a QVM module behind the same module traits. Four tiers, enforced by
`guardrails.toml` and `check_sdk_tiers` in the guardrail script:

```
Tier 3  apps/<game>-web, apps/<game>-native   (wiring only, ModuleSpec)
          |                |
          v                v
Tier 2  engine, runtime, server, client, render, audio, collision, qvm,
        bots, host-web, host-native, and the rest of the engine
          |
          v
Tier 0  game-api, cgame-api, ui-api, sdk-types, math, abi
          (no_std, forbid unsafe, no engine dependencies)
          ^
          |
Tier 1  <game>-game, <game>-cgame, <game>-ui, <game>-shared
        (no_std, forbid unsafe, zero globals)
```

- Tier 0 depends only on Tier 0, and a module API never depends on
  another module API.
- Tier 1 game, cgame, and UI crates depend on their own module API,
  the non-API Tier 0 crates, and Tier 1 shared crates. They cannot name
  each other or any engine crate, so the cgame observes the world only
  through snapshots and host queries. A shared crate sees `sdk-types`
  and `math` only.
- Tier 2 never depends on Tier 1 or Tier 3. Tier 3 may name every lower
  tier and no other Tier 3 crate.
- Tier 0 and Tier 1 crates take no `std` or `unsafe` exemption. The
  transpiled QVM guest crates under `guest/` are the named legacy
  exception (`legacy_guest = true` in `guardrails.toml`), including the
  no-globals exemption, which names those crates rather than the
  directory.
- The first SDK game is push-cube: `movement` and `pushcube-shared`
  are the shared crates, `pushcube-game`/`pushcube-cgame`/`pushcube-ui`
  the module crates, and `apps/pushcube` the wiring. Its asset pack
  is asset-only (`pushcube/pak0.pk3` through the composition overlay);
  module code is linked in, not read from the pack. The app's
  `legacy-qvm` feature gates the mixed-slot QVM constructors;
  composition driving registered modules through the frame loop is
  the remaining cutover, so parity is proven by direct module drive
  against recording hosts in the app crate's tests.
- The target range (`range-shared`/`range-game`/`range-cgame`) is
  the second SDK game, the hull/hitbox split made playable. It
  registers through the same app (`range_module_spec`,
  `IDT3_SDK_APP=range`) with the push-cube UI; its asset pack is
  `range/pak0.pk3` from `examples/target-range/build-assets.py`.
- Nondeterministic crates (entropy, wall clocks, randomized hashing,
  global-state helpers) are banned in `guardrails.toml`. Time and
  randomness are inputs the host passes in.

## Interfaces

Checked in review of each slice.

- **Plain structs and methods; data in, data out.** C structures and
  function boundaries are not the template.
- **Time and randomness are inputs.** The engine is stepped through
  `Engine::step(FrameInput) -> FrameOutput`. `FrameInput` carries the
  clock, events, received datagrams, and completed fetches. The harness
  and the browser call the same function.
- **Errors are `Result`.** A system reports what went wrong. Only `runtime`
  decides whether that drops the connection or is fatal. Module calls
  return `Result<_, ModuleFault>` where a QVM guest called `trap_Error`.
  An accidental panic in trusted SDK game code aborts the wasm instance;
  that trade is stated in `sdk-types` and is why module code returns
  faults instead of unwrapping.
- **Re-entrancy is cooperative.** A host call that must enter the module
  again (console command executed now, screen update, client drop)
  returns `HostStep::Nested` instead of calling back through a borrowed
  module. The caller drives the nested call with disjoint module and
  host borrows, then resumes the host. No interior mutability, no
  statics, and the borrow checker rejects holding a reference into
  module state across a re-entrant call.
- **World entities split from private game state.** The shared entity
  and player state the engine reads lives behind `WorldEntities` in
  `game-api`, passed explicitly into world-touching host queries. A
  native game owns dense vectors; the QVM adapter reads and writes the
  same fields in guest memory. There is no `LocateGameData` in native
  games.
- **No trait with a single implementation.**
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
