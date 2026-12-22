# Box view

Provisional check for `R_SetupProjectionOrtho` (`renderergl2/tr_main.c`): the matrix and the five
side planes of a view through a box (the sun's shadow cameras, which the seeded demo and corpus
never draw). Answered by `render::through_box` through `idt3_rs_projection_box`
(`binder/src/projection.rs`); C keeps the plane type, sign bits and flag. The C body stays as the
reference under `IDT3_C_ORTHO`.

`check.py` cuts the function out of `tr_main.c`, builds it twice (C reference, product text asking
Rust) with emcc, and compares the matrix, planes and flags bit for bit for 200,000 random views
(either box corner order, infinity, NaN, zero).

`--negative-test`: a library that writes nothing, and 8 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
