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
