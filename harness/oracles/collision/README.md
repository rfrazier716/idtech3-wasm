# Collision and visibility: Rust against cm_*.c

Fix-plan 5.2. Builds two Wasm programs from the same `driver.c` and `host.c`:
one with the C collision files (`cm_load.c`, `cm_patch.c`, `cm_polylib.c`,
`cm_test.c`, `cm_trace.c`), and one with what the product links (`cm_rust.c`
and `libidt3_binder.a`). Both run in Node on the build's real OpenArena `.bsp`
maps plus generated synthetic maps, printing every observable result (trace
fields, work counters, point contents, leaves, PVS hashes, area portals,
submodel bounds, entity string hash, debug polygons, and error strings).

```sh
.venv/bin/python harness/oracles/collision/check.py --negative-test
```

| Section | What |
|---|---|
| `world` | Every `.bsp` map in the build's packs: map load & `clientload` cache, submodel bounds, point leaves, clusters, areas, PVS rows, box leafnums (with overflow/`lastLeaf`), point contents, box/point/capsule/zero-length/start-in-solid sweeps, targeted patch sweeps, `cm_noCurves`, `cm_playerCurveClip`, transformed/rotated submodels, `CM_TempBoxModel`, and `CM_DrawDebugSurface` |
| `synth` | Generated map with beveled brushes, curved/wrapped patches, rotating submodels, area portals (open/close/refcounts/unions/`cm_noAreas`/`CM_WriteAreaBits`) |
| `unvised` | Generated map with no visibility lump (`!vised` all-`0xFF` PVS fallback) |
| `capsule` | Generated 255-submodel map exercising capsule-vs-capsule and bbox-vs-capsule sweeps/position tests, plus handle error checks |
| `errors` | Unloaded-map queries (`CM_ClearMap`), missing/empty names, and malformed BSP error messages |

`corpus.py` generates all synthetic maps into `{out}/corpus/`; no assets are committed.

## Negative test

`--negative-test` proves the oracle has teeth:

- `stub.c`, a do-nothing collision stub, must fail in every section (`world`,
  `synth`, `unvised`, `capsule`, `errors`).
- `faults.c` wraps `idt3_rs_cm_*` seams between `cm_rust.c` and the Rust
  library, injecting 22 targeted faults one at a time (dropped fraction,
  corrupted plane/flags/contents/solid flags, ignored capsule/rotation/origin/
  cvars, broken PVS/areas/leafs/bounds/debug surface/load errors). Every fault
  must be caught.
