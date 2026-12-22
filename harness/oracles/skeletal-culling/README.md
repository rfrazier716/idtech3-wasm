# Skeletal model culling oracle

Checks the culls of MDR and IQM models, `R_MDRCullModel` (`tr_animation.c`)
and `R_CullIQM` (`tr_model_iqm.c`): is a model, drawn between two frames, in
the view. Both now hand their frames to `R_CullFrames` (`tr_mesh.c`), the same
Rust decision as MD3 (`Frustum::model_staged` in `rust/render/src/cull.rs`,
through `idt3_rs_cull_model`); IQM asks as a scaled model does, box only. The
C bodies stay under `IDT3_C_CULL` as the reference.

`driver.c` asks 200,000 random views (four or five planes, axial and slanted),
poses (rotated, scaled, far away), and three frames, once as an MDR (frames
strided by 0 to 3 bones, at an offset after the header, bones as garbage) and
once as an IQM (the same boxes; one in twenty without boxes), with `r_nocull`
and frame/old frame choices, and prints a hash every hundred answers. The hash
covers the answer and the twelve `tr.pc` counters. `--negative-test`: a library
that sees everything and 11 faults (balls asked for IQM, balls never asked for
MDR, old frame's ball or box ignored, `r_nocull`, far plane, center or radius
lost in the MDR copy, a box corner lost, the counters of an agreed clip or a
box answer).

The seeded demo and the packs have no MDR or IQM models, so nothing else
reaches this code. Limit: frames out of range are not tried (the callers clamp
them first).
