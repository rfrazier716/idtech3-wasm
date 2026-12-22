# quad-batch

Provisional check for generated geometry joining the draw batch: rust/render
`Batch::stamp` and `Batch::fan` (through `binder/src/batch.rs`,
`idt3_rs_batch_stamp` and `idt3_rs_batch_fan`) against `RB_AddQuadStampExt`
and `RB_SurfacePolychain` in `engine/code/renderergl2/tr_surface.c`, with
`R_VaoPackNormal` and `R_VaoPackColor` of `tr_vbo.c`.

The seeded demo draws sprites, autosprite faces and impact marks through
these paths, so the corpus pictures observe them; this check adds what they
cannot reach: stale batch contents (the position's fourth float, the columns
each path leaves alone, the slot past the new geometry), polygons of fewer
than three corners (corners written, no triangle), signed zeros in the facing
direction, and batch offsets near the 16-bit index wrap.

`check.py` extracts the real C functions, builds them natively behind
`stand_in.h`, and compares every column bit for bit with Rust fed the same
input and stale tail.

    .venv/bin/python harness/checks/quad-batch/check.py --negative-test

`--negative-test` breaks the Rust side seven ways (position fourth float
written, quad diagonal changed, facing normal not reversed, polygon colors
scaled by 256 instead of 257, polygon rebase off by one, quad color not
rounded, quad corner summed in another order) and runs a stub that writes
nothing; each must be caught.
