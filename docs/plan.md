# Plan

## Goal

A tight idTech3 runtime in WebAssembly that content packs (QVM modules
+ pk3 assets) load into, so multiple shooters can be built/brought in
on one engine: base Quake 3, a Facing Worlds style CTF pack with bots,
class-based ET-style packs, and beyond. The engine is then
reimplemented incrementally in Rust behind the same QVM trap
interface, with opt-in extensions new packs can use.

Developed standalone; the LAN portal consumes it later through a small
JS embedding API (canvas, input, pk3 loading, datagram transport
callback for WebRTC).

## Why idTech3

- Game logic is sandboxed QVM bytecode behind a narrow trap ABI.
  A content pack is data, not a rebuild.
- C codebase, SDL2, fixed-function GL: ports to Wasm cleanly.
- pk3 assets are zips: fetch and mount.
- Snapshot netcode over UDP datagrams maps onto unordered/unreliable
  WebRTC DataChannels.
- OpenArena assets are free and redistributable: click-and-play
  default content, no proprietary game data required.

## Phases

### Phase 0: original engine in Wasm + harness

- ioquake3 as squashed subtree under `engine/`, Emscripten build.
- Playable in browser: one map, bots, joinable over the datagram
  transport callback.
- Repeatable validation harness (see harness.md): event ledger
  recording/replay, demo golden tests, screenshot diffs, VM
  conformance tests, all runnable headless in CI.
- Exit criteria: a friend can open a link and play; harness runs green
  in CI against the stock engine, establishing golden outputs.

### Phase 1: harness hardening

- Map/shader corpus, trap-trace recording, netcode loopback tests
  with simulated latency/loss, performance budget on Deck-class
  hardware.

### Phase 2: strangler fig Rust replacement

Replace subsystems in order of boundary cleanliness, each gated by
the harness staying green, each shipping:

1. QVM interpreter (Rust, Wasm module called from C shell)
2. Filesystem / pk3 layer
3. Sound mixer
4. Renderer in slices (BSP world, models, shader stages) on wgpu
5. Server/netcode last; protocol may fork here since we control
   both ends

End state: Rust engine targeting Wasm natively, no Emscripten.
A native build stays alive as a test target (faster harness,
better debugging); Wasm is the product.

### Phase 3: extensions

Opt-in, capability-negotiated, old packs untouched:

- Entity cap raised (10x) with extended snapshot encoding
- Physics trap set (rigid bodies via Rapier) beside brush traces
- New content packs using them

Compatibility is one-directional: old content on new engine.
New content may require the new engine.

## Principles

- Every phase ends playable. No six-month branches.
- Compatibility is proven by the harness, not asserted.
- Equivalence is semantic, not structural (see harness.md). Internals
  are free to change; observable behavior is the contract.
- Upstream patches small and marked, so subtree pulls merge cleanly.
