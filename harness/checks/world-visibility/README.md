# World visibility check (fix-plan 6.9)

Which surfaces of the map a view draws: `rust/render/src/world.rs` through
`tr_world_rust.c` (reference) over the check-local shim in `shim/`, which
calls the render world API directly (E5 re-root; this check never links
the binder), against `R_MarkLeaves`, `R_RecursiveWorldNode` and the world
part of `R_AddWorldSurfaces` in `tr_world.c` (`IDT3_C_WORLD`). Case
volume, the 26 faults, and the stub are unchanged.

`driver.c` loads each map of the harness pack with the renderer's own
`RE_LoadWorldMap`, then runs 20,000 views per map through `R_AddWorldSurfaces`
and prints, per view: every draw-list entry (surface, sort key with entity,
fog, light and shadow flags, cubemap), the light and shadow bits left on each
drawn surface, the visible bounds, `c_leafs` and the light-surface counters,
`dlightMask`, the hash of brush-model surfaces stamped for the same view, the
`r_showcluster` state, and the `cluster:` / `found cluster:` console lines.

Views revisit eight remembered places so the five cluster sets hit, miss,
rotate and are thrown away (area mask changed, `r_showcluster` changed). They
cover perspective and orthographic frusta with and without far plane, stereo
offsets, depth-shadow and shadow-map views, portal PVS origins, closed areas,
`r_lockpvs`, `r_nocull`, `r_nocurves`, `r_facePlaneCull`, `r_drawworld 0`,
`RDF_NOWORLDMODEL`, 0 to `MAX_DLIGHTS + 3` lights and 0 to
`MAX_DRAWN_PSHADOWS + 3` player shadows. Seven materials give front, back and
two-sided faces.

Two things the driver does on purpose:

- At each map it clears `tr.visCounts`, as `R_Init` (from
  `RE_BeginRegistration`) does in the product. Without it, C with `r_lockpvs 1`
  across a map change sees nothing, which the product never does.
- No leaf of the pack's maps lists a brush-model surface, so every 37th
  leaf-surface entry is pointed at one. Otherwise the stamping that makes doors
  and platforms skip surfaces already drawn in the view is never compared.

```
.venv/bin/python harness/checks/world-visibility/check.py [--negative-test] [--all-maps] [--views N]
```

Result, 2026-12-22: 3 maps, 68,900 lines, 0 differences (40,826 views with
surfaces, 18,635 with lit surfaces, 18,093 shadow views, 7,332 orthographic,
8,034 `cluster:` and 860 `found cluster:` lines, 13,346 views stamping brush
surfaces). A library that sees nothing, and each of 26 faults in `faults.c`
(surface kinds, clusters, vis, world-surface count, area-change and
`r_showcluster`-change invalidation, far plane, lock, face culling,
orthographic, view purpose, shadows, closed areas, curves, PVS origin, dark
lights, leaf count, bounds, brush stamping, cache index in the note, the
`modified` hand-back, dropped, extra-lit and reordered surfaces) are caught.
About 40 seconds.

Not covered: brush models themselves (`R_AddBrushModelSurfaces` is still C in
both builds), and maps outside the harness pack unless `--all-maps`.
