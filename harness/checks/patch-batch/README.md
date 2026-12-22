# patch-batch

Provisional check for curved surfaces (patches) joining the draw batch:
rust/render `CurveView::allowed_error`, `lines_kept` and `Batch::grid`
(through `binder/src/batch.rs`: `idt3_rs_patch_allowed`, `idt3_rs_patch_keep`,
`idt3_rs_batch_grid`) against `LodErrorForVolume` and `RB_SurfaceGrid` in
`engine/code/renderergl2/tr_surface.c`.

The seeded demo and the renderer scenes draw patches, so the corpus pictures
observe the common case; this check adds what they cannot reach: tolerances
below zero (no interior line dropped) and zero, line errors exactly at the
allowed error and not a number (never tolerated), bodies with arbitrary axes,
one-line patches (the line kept twice: degenerate triangles), every vertex
attribute mask, stale batch contents (the position's fourth float, columns the
material does not read, the slot past the grid), and batch offsets near the
16-bit index wrap.

    .venv/bin/python harness/checks/patch-batch/check.py --negative-test

`--negative-test` breaks the Rust side seven ways (radius ignored, allowed
error off by one part in 10,000, last column dropped, interior rows dropped,
position written though the material does not read it, triangles wound the
other way, position fourth float written) and runs a stub that writes nothing;
each must be caught.

Limit: the batch here is large enough that the flush between strips, which
stays C, never runs; the corpus and renderer scenes cover it.
