# Model culling oracle

Checks `R_CullModel` (`tr_mesh.c`): is a model, drawn between two frames, in the
view. Rust (`rust/render/src/cull.rs`, `binder/src/cull.rs`) against the C body
kept under `IDT3_C_CULL`.

`driver.c` asks 200,000 random views (four or five planes, axial and slanted),
poses (rotated, scaled, far away), frame triples, frame and old frame choices,
`r_nocull`, and prints a hash every hundred answers. The hash covers the answer
and the twelve `tr.pc` counters, so the r_speeds statistics of the ball and box
tests are compared too. `--negative-test`: a library that sees everything and 8
faults (scaled flag, old frame, `r_nocull`, far plane, counters, an agreed clip).

Limit: models with `frame` out of range are not tried (C reads past the array).
