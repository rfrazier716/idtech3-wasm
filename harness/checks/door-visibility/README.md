# Door and platform visibility check

Which surfaces of a door or platform (brush model) a view draws, in
`rust/render` (`Map::select_door`, driven natively through `drive.rs`;
E5 re-root), against the C code in `tr_world.c`
(`IDT3_C_WORLD`: `R_CullSurface`, `R_DlightSurface`, `R_PshadowSurface`,
`R_AddWorldSurface`, `R_AddBrushModelSurfaces`). The C arm is `driver.c`
in Wasm; the Rust arm mirrors its view generation exactly, with the map
loading and the shim glue around the crate (materials by name hash, sort
keys, counters, cluster notes, the shared skip-surface owner quirk of the
driver hash) made as the C glue made them.

Same driver as `world-visibility`, plus, after each world view, a door: a random
range of the map's brush surfaces, placed and turned anywhere (half the time
near the origin, in reach of the lights), with some surfaces already stamped for
the view. It compares draw list entries with sort key and light bits, the light
counters and the surfaces stamped.

The driver caps lights at `MAX_DLIGHTS` for doors, as `RE_AddDynamicLightToScene`
does: beyond it C shifts 1 by 32 or more, and its answer depends on the target.

```
.venv/bin/python harness/checks/door-visibility/check.py [--negative-test] [--views N]
```

Result: 3 maps, 20,000 views each, about 14,500 doors per run, 0 differences,
1,521 with a surface drawn and 215 with a lit one. A library that sees
nothing (`stub.c` semantics, fault 16 in `drive.rs`), and faults 4, 5, 7 and
9 to 15 (`faults.c` semantics in `drive.rs`, in the door entry point they sat
in: lights asked always, face culling, no-cull, orthographic, view purpose,
lights dropped, a surface dropped, replaced, a light flipped, order) are
caught, against a fresh C reference run. Faults 1 (eye in world space), 2 (no
turn), 3 (no move), 6 (far plane) and 8 (r_nocurves) are NOT caught by these
views: too few doors reach those tests. Not required by the check.
