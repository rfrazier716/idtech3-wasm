# mesh-batch

Provisional check for an entity's model surface joining the draw batch:
rust/render `Batch::mesh` (through `binder/src/batch.rs`,
`idt3_rs_batch_mesh`) against `RB_SurfaceMesh` and `LerpMeshVertexes` in
`engine/code/renderergl2/tr_surface.c`, with `VectorLerp` of `tr_extramath.c`.

The seeded demo draws players and items through this path, so the corpus
pictures observe it; this check adds what they cannot reach: stale batch
contents (the position's fourth float, columns the path leaves alone, the
slot past the new geometry), full-range normals and tangents (blended shorts
truncate toward zero; blended normals get a zero fourth component, blended
tangents keep the new frame's), backlerp of exactly 0 and 1 and frames equal
or not, empty surfaces, and batch offsets near the 16-bit index wrap.

    .venv/bin/python harness/checks/mesh-batch/check.py --negative-test

`--negative-test` breaks the Rust side six ways (position fourth float
written, blended normal w kept, blended tangent w zeroed, backlerp clamped
below 1, blend written in another order, picture coordinates swapped) and
runs a stub that writes nothing; each must be caught.
