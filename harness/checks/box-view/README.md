# Box view

Provisional check for `R_SetupProjectionOrtho` (`renderergl2/tr_main.c`): the matrix and the five
side planes of a view through a box (the sun's shadow cameras, which the seeded demo and corpus
never draw). Answered by `render::through_box`; C keeps the plane type, sign bits and flag.
The C body stays as the reference under `IDT3_C_ORTHO`.

`check.py` cuts the C function out of `tr_main.c`, builds it with emcc, and
builds the Rust arm natively (`drive.rs`, calling `render::through_box`
directly and applying the C shim's plane type, sign bits and flag, E5
re-root). It compares the matrix, planes and flags bit for bit for
200,000 random views (either box corner order, infinity, NaN, zero).
Case generation in `drive.rs` mirrors `driver.c` exactly.

`--negative-test`: a library that writes nothing (fault 9, the old
`stub.c` semantics), and 8 faults (faults 1-8 in `drive.rs`, the old
`faults.c` semantics), must all be caught.

Run: `python3 check.py [--negative-test]`.
