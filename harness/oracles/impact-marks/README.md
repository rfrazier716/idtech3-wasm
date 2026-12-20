# Impact marks: Rust against tr_marks.c

Fix-plan 6.2. A bullet hole or a scorch mark is a polygon that the guest
projects onto the world (`CG_CM_MARKFRAGMENTS`). It gets back the pieces of the
surfaces that the polygon covers, and draws them itself.

Builds two programs from the same `driver.c`: one with `tr_marks.c`, one with
what the product links (`tr_marks_rust.c` and the Rust library). Both are Wasm,
run in node, and load maps with the renderer's own `RE_LoadWorldMap`, so patches
are subdivided and stitched as in the game. They project the same polygons and
print, for each, the number of pieces and a hash of both guest buffers,
including the part that must not be touched. The lines must be equal. There is
no tolerance.

```sh
.venv/bin/python harness/oracles/impact-marks/check.py --negative-test
```

`--all-maps` takes the maps of all packs in the build, not only those of the
harness pack. Nothing from them is committed.

| | What |
|---|---|
| Maps | Each as it is, and in two changed versions: surfaces that take no marks, triangle meshes, planes at odd angles, surfaces listed in random leaves, huge surfaces |
| Polygons | 1 to 70 corners, 1 to 4,000 units wide, aimed at a random surface, straight or at an angle; some the wrong way round; long, short, and no path |
| Guests | Meshes wanted or not, too little room for points or pieces, the answer written over the question, infinite and undefined coordinates |

## Negative test

`--negative-test` shows that the comparison has teeth:

- `stub.c`, a library that does nothing, has to be noticed.
- `faults.c` sits between the C shim and the Rust library and spoils one thing
  at a time (19 faults: a surface missing, a patch taken for a mesh, one point
  of room more, two pieces swapped). Each has to be caught.

## Where Rust differs on purpose

- With room for no pieces at all, C writes the first one anyway, past the end of
  the guest's buffer. Rust writes nothing. The driver does not ask for this;
  `rust/render/tests/decal.rs` does.
- Before a map is loaded, C reads through a null pointer. Rust finds no pieces.
- Minus zero counts as zero. C adds a vertex normal times zero to some corners,
  which can change the sign.
