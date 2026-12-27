# Light at a point: Rust against tr_light.c

Fix-plan 6.3. The map compiler stores light in a coarse grid. Guests ask for
the light at a point (`CG_R_LIGHTFORPOINT`), the renderer lights models with it
and adds the dynamic lights, and the vertices of a map take the direction of
their light from it when it loads.

Builds two programs. The C arm is `driver.c` with the C code in
`tr_light.c` (`IDT3_C_LIGHTING`), Wasm run in node, loading maps with the
renderer's own `RE_LoadWorldMap`. The Rust arm is `drive.rs`, a native
binary calling `render::LightGrid` in `rust/render` directly (E5 re-root),
with the case generation of `driver.c` mirrored exactly, evaluation order
included, and the map loading and shim glue around the crate (grid bounds,
overbright shifts, hdr colors, entity fallback, debug text) made as the C
glue made them. They ask the same questions and print a hash of each
answer. The lines must be equal. There is no tolerance.

```sh
.venv/bin/python harness/checks/light-grid/check.py --negative-test
```

`--all-maps` takes the maps of all packs in the build, not only those of the
harness pack. Nothing from them is committed.

| | What |
|---|---|
| Grids | Those of the maps; 60 generated ones: one sample thick, odd cell sizes, many walls, overbright shifts, 16-bit colors (`lightgrid.raw`), samples that do not fit the map |
| Points | Inside the grid, exactly on samples, at the edge, far outside, infinite and undefined |
| Entities | 0 to 32 dynamic lights, some in the same place; a lighting origin of their own; no world (menus); light already calculated; `r_ambientScale`, `r_directedScale`, and the text of `r_debugLight` |
| Vertices | The light direction of every vertex of the maps |

## Negative test

`--negative-test` shows that the comparison has teeth:

- A library that does nothing (`stub.c` semantics, fault 19 in `drive.rs`)
  has to be noticed.
- `faults.c` semantics live in `drive.rs`, each fault in the entry point it
  sat in, spoiling one thing at a time (18 faults: the grid one unit off, an
  exact sine table, one color off by its last bit, the last lamp missing).
  Each has to be caught, against a fresh C reference run.

## Where Rust differs on purpose

- For entities, minus zero counts as zero. C leaves a sign on the direction of
  an entity that gets no directed light at all. Answers to guests are compared
  with the sign.
- `ambientLightInt` is no longer filled in. Nothing reads it.
- With a world too small for a single sample and an empty light lump, C reads
  behind the end of the grid. Rust has no grid then. The driver does not ask
  for this; `rust/render/tests/light.rs` does.
