# Impact marks: Rust against tr_marks.c

Fix-plan 6.2. A bullet hole or a scorch mark is a polygon that the guest
projects onto the world (`CG_CM_MARKFRAGMENTS`). It gets back the pieces of the
surfaces that the polygon covers, and draws them itself.

Builds two programs. The C arm is `driver.c` with `tr_marks.c`, Wasm run in
node, loading maps with the renderer's own `RE_LoadWorldMap`, so patches are
subdivided and stitched as in the game. The Rust arm is `drive.rs`, a native
binary calling `render::MarkedWorld` in `rust/render` directly (E5 re-root),
with the case generation of `driver.c` mirrored exactly, Vary and evaluation
order included, and the map loading and shim glue around the crate made as
the C glue made them. They project the same polygons and print, for each,
the number of pieces and a hash of both guest buffers, including the part
that must not be touched. The lines must be equal. There is no tolerance.

```sh
.venv/bin/python harness/checks/impact-marks/check.py --negative-test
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

- A library that does nothing (`stub.c` semantics, fault 20 in `drive.rs`)
  has to be noticed.
- `faults.c` semantics live in `drive.rs`, each fault in the entry point it
  sat in, spoiling one thing at a time (19 faults: a surface missing, a patch
  taken for a mesh, one point of room more, two pieces swapped). Each has to
  be caught, against a fresh C reference run.

## Where Rust differs on purpose

- With room for no pieces at all, C writes the first one anyway, past the end of
  the guest's buffer. Rust writes nothing. The driver does not ask for this;
  `rust/render/tests/decal.rs` does.
- Before a map is loaded, C reads through a null pointer. Rust finds no pieces.
- Minus zero counts as zero. C adds a vertex normal times zero to some corners,
  which can change the sign.
