# normal-deform

Provisional check for `deformVertexes normal`: rust/render `Wiggle` (through
`binder/src/deform.rs`, `idt3_rs_deform_normals`) against
`RB_CalcDeformNormals` in `engine/code/renderergl2/tr_shade_calc.c`.

The seeded demo and the renderer scenes do not reach a material with
`deformVertexes normal`, so the corpus cannot observe this output.

`check.py` extracts the real C function and what it calls (`Q_rsqrt`,
`VectorNormalizeFast`, `R_VaoPackNormal`, `R_VaoUnpackNormal`), builds them
natively with the C noise field (`tr_noise.c`, `rand()` redirected to a seeded
stream), runs seeded batches (positions at three scales, random and zero
normals, zero and nonzero amplitude and frequency, whole and fractional
times) and compares every packed normal bit for bit with Rust, fed the same
`rand()` draws.

    .venv/bin/python harness/checks/normal-deform/check.py --negative-test

`--negative-test` breaks the Rust inputs six ways (noise draws, amplitude,
frequency, position, packed normal, axis order and time) and runs a stub that
leaves the normals alone; each must be caught.
