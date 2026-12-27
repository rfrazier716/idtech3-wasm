# Model culling check

Checks `R_CullModel` (`tr_mesh.c`): is a model, drawn between two
frames, in the view. `render::Frustum::model_staged` in
`rust/render/src/cull.rs`, driven natively by `drive.rs` (E5
re-root, with the C shim's r_speeds counters applied there),
against the C body kept under `IDT3_C_CULL`.

`check.py` builds the C arm with emcc and the Rust arm with cargo,
and compares every answer and the twelve `tr.pc` counters for
200,000 random views (four or five planes, axial and slanted),
poses (rotated, scaled, far away), frame triples, frame and old
frame choices, and `r_nocull`, so the r_speeds statistics of the
ball and box tests are compared too. Case generation in `drive.rs`
mirrors `driver.c` exactly. Every answer must occur.

`--negative-test`: a library that sees everything (fault 9, the old
`stub.c` semantics) and 8 faults (faults 1-8 in `drive.rs`, the old
`faults.c` semantics: scaled flag, old frame, `r_nocull`, far
plane, counters, an agreed clip) must be caught, against a fresh C
run of 20,000 queries.

Limit: models with `frame` out of range are not tried (C reads past
the array).
