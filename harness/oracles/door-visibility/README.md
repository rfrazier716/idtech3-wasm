# Door and platform visibility oracle

Which surfaces of a door or platform (brush model) a view draws, in
`rust/render` (`Map::select_door`) through `tr_world_rust.c`
(`R_AddBrushModelSurfaces`), against the C code in `tr_world.c`
(`IDT3_C_WORLD`: `R_CullSurface`, `R_DlightSurface`, `R_PshadowSurface`,
`R_AddWorldSurface`, `R_AddBrushModelSurfaces`).

Same driver as `world-visibility`, plus, after each world view, a door: a random
range of the map's brush surfaces, placed and turned anywhere (half the time
near the origin, in reach of the lights), with some surfaces already stamped for
the view. It compares draw list entries with sort key and light bits, the light
counters and the surfaces stamped.

The driver caps lights at `MAX_DLIGHTS` for doors, as `RE_AddDynamicLightToScene`
does: beyond it C shifts 1 by 32 or more, and its answer depends on the target.

```
.venv/bin/python harness/oracles/door-visibility/check.py [--negative-test] [--views N]
```

Result: 3 maps, 20,000 views each, about 14,500 doors per run, 0 differences,
1,521 with a surface drawn and 215 with a lit one. A library that draws no
doors, and faults 4, 5, 7 and 9 to 15 in `faults.c` (lights asked always, face
culling, no-cull, orthographic, view purpose, lights dropped, a surface
dropped, replaced, a light flipped, order) are caught. Faults 1 (eye in world
space), 2 (no turn), 3 (no move), 6 (far plane) and 8 (r_nocurves) are NOT
caught by these views: too few doors reach those tests. Not required by the check.
