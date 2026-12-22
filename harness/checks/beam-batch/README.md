# beam-batch

Provisional check for beams joining the draw batch: rust/render `Ribbon`,
`Rings`, `Batch::ribbon` and `Batch::ring` (through `binder/src/batch.rs`,
`idt3_rs_beam`, `idt3_rs_batch_ribbon`, `idt3_rs_rings`,
`idt3_rs_batch_ring`) against `RB_SurfaceRailCore`,
`RB_SurfaceLightningBolt` and `RB_SurfaceRailRings` (with `DoRailCore`,
`DoRailDiscs`) in `engine/code/renderergl2/tr_surface.c` and the `q_math.c`
helpers they call.

The seeded demo may not fire a rail gun or lightning gun at all, so the
corpus pictures cannot be relied on for these paths. This check covers
them, including what no picture shows: stale batch contents (the alpha
column and the position's fourth float are never written), beams of no
length, beams along an axis, long shots of hundreds of discs (corners
walked by repeated addition), negative cvar widths, and batch offsets near
the 16-bit index wrap.

`check.py` extracts the real C functions, builds them natively behind
`stand_in.h`, and compares every column bit for bit with Rust fed the same
input and stale tail.

    .venv/bin/python harness/checks/beam-batch/check.py --negative-test

`--negative-test` breaks the Rust side eight ways (dim first corner not
dimmed, alpha written, length not truncated, bolt strands not twisted, disc
corners placed by multiplication instead of walked, disc diagonal changed,
rebase off by one, bolt drawn from the wrong end) and runs a stub that writes
nothing; each must be caught.
