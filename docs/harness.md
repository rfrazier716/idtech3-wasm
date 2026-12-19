# Validation harness

## Idea: event ledger

Q3 funnels everything through narrow streams: the sysEvent input
queue, usercmds, snapshots, and trap calls between engine and VM.
Demo files already record snapshot streams. The harness generalizes
this into an **event ledger**: record events at boundaries with
timestamps on the reference engine, replay into any implementation,
compare observable behavior.

Ledger contents:

- Input events (keys, mouse deltas, usercmds) with frame timestamps
- Network packets both directions (for isolated client/server tests)
- Trap call trace (arguments and returns) for VM-layer tests
- RNG seeds; wall-clock reads virtualized

Determinism enemies to pin: float operation ordering, timing
dependent paths, uninitialized reads, hash iteration order.

## What "matches" means

Not structural checksums. Byte-identical state would lock us into
legacy data models and make every internal improvement a test
failure. Equivalence is defined per layer, over meaning:

1. **VM execution: exact.** Same bytecode + same trap returns =>
   same trap calls, same order, same arguments (floats within
   epsilon). The ABI is the contract.
2. **Simulation state: semantic, with tolerance.** Project state
   into a canonical snapshot (entities by stable ID, position,
   velocity, health, team, weapon, score, game time). Discrete
   fields exact; continuous fields within tolerance. Storage layout
   is free: ECS, hashmap, anything.
3. **Rendering: perceptual.** Screenshot diffs with perceptual
   tolerance, not pixel equality. Catches missing geometry and
   broken shaders without locking in the fixed-function pipeline.
4. **Protocol: semantic.** Snapshot streams decoded to entity
   states and compared as in (2), so the wire format can fork
   later while observed behavior stays equivalent.

## Test layers

- **VM conformance**: small QVM programs per opcode/trap, outputs
  and trap traces compared across implementations.
- **Record/replay**: trap transcripts from the reference engine
  replayed into the subsystem under replacement.
- **Demo golden tests**: same demo, fixed-timestamp screenshots,
  perceptual diff. OpenArena assets/demos keep the corpus legal.
- **Map corpus**: maps covering shader features, patches, fog,
  sky, terrain; fixed cameras, diffed renders.
- **Netcode loopback**: two instances, scripted inputs, simulated
  latency/loss; assert state convergence.
- **Performance budget**: frame time with a bot match on
  Deck-class hardware; Wasm size budget.

## Running

Headless in CI. Native build for fast harness runs; Wasm build is
the product and gets its own smoke tests in a headless browser.

## Ledger playback stepping

Replay is stepped, not free-running. The harness controls playback
state frame by frame:

- **Step**: advance one input event / one engine frame at a time
  from the ledger. In the stock engine the primitive is the console
  command buffer (`+wait N` between injected commands, timedemo for
  demo streams); the Rust runtime exposes an explicit step API.
- **Sample**: every N frames (default 30) capture an in-engine
  screenshot plus a semantic state snapshot (layer 2 projection).
  Screenshots are heuristic perceptual checks, not per-frame truth;
  state snapshots carry the strict equivalence.
- **Compare**: screenshot diff with perceptual tolerance, state diff
  with per-field tolerance, both at the sample cadence. Divergence
  localizes to a 30-frame window, then bisect by stepping.

Implemented now: `harness/smoke.py` injects `+wait N` +
`screenshotJPEG` via URL args and reads the shot out of MEMFS;
`--map`/`--timedemo` select the stream. TODO: periodic sampling
during timedemo (config-driven screenshot every N frames), state
snapshot projection, diff tooling. Blocked on the SwiftShader
context-loss issue documented in harness/README.md.

## Content packs for tests

Tests load a minimal harness pack (~23MB: QVMs, one map + dependency
closure, menu/gfx, demo), built by `tools/make-harness-pack.py`
from fetched OpenArena assets into gitignored `dist/`. Assets are
never committed. Gameplay loading direction: IDBFS cache with
fetch-on-demand per map/pack, not whole-set preload.
