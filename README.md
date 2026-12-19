# idtech3-wasm

A tight WebAssembly port of the idTech3 engine (ioquake3), built as a
standalone runtime that content packs load into: QVM game modules plus
pk3 assets. One engine build, many shooters.

Long term, the engine is reimplemented piece by piece in Rust behind the
same QVM trap interface (strangler fig), validated continuously against
the original engine with an event-ledger harness. Backwards compatible
core, opt-in extensions (higher entity caps, swappable physics) for new
content packs.

This repo is developed separately from the LAN portal that will consume
it. The contract is a small JS embedding API: canvas, input, pk3
loading, and a datagram transport callback.

## Status

Phase 0: original engine in Wasm, playable, with a repeatable
validation harness. See [docs/plan.md](docs/plan.md).

## Layout

- `engine/` — ioquake3, squashed git subtree (upstream patches marked)
- `web/` — embedding page and JS API
- `harness/` — event ledger, replay, equivalence checks
- `docs/` — plan, architecture, harness design
- `tools/` — build and test scripts

## Licensing

Engine is GPL (ioquake3). Game data is not in this repo; OpenArena's
free assets are the default content pack.
