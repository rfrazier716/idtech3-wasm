# surface-batch

Provisional check for a stored surface joining the draw batch: rust/render
`Batch::gather` (through `binder/src/batch.rs`, `idt3_rs_batch_gather`)
against `RB_SurfaceVertsAndIndexes` in `engine/code/renderergl2/tr_surface.c`.

The seeded demo draws world faces through this path, so the corpus pictures
observe it; this check adds what they cannot reach: every attribute mask,
stale batch contents (the position's fourth float, unneeded columns, the slot
past the surface), and batch offsets near the 16-bit index wrap.

`check.py` extracts the real C function, builds it natively behind
`stand_in.h`, and compares every column bit for bit with Rust fed the same
surface and stale tail.

    .venv/bin/python harness/checks/surface-batch/check.py --negative-test

`--negative-test` breaks the Rust side six ways (position fourth float
written, index rebase not wrapped, light direction bit dropped, tangent and
normal swapped, rebase off by one, one vertex too many written) and runs a
stub that writes nothing; each must be caught.
