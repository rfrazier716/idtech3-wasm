# Skeletal model culling check

Checks the culls of MDR and IQM models, `R_MDRCullModel`
(`tr_animation.c`) and `R_CullIQM` (`tr_model_iqm.c`): is a model,
drawn between two frames, in the view. Both hand their frames to
the same Rust decision as MD3 (`render::Frustum::model_staged` in
`rust/render/src/cull.rs`), driven natively by `drive.rs` (E5
re-root, with the C shims' r_speeds counters, the MDR frame copy,
and the IQM cases applied there); IQM asks as a scaled model does,
box only, and answers clip when it has no boxes. The C bodies stay
under `IDT3_C_CULL` as the reference.

`check.py` builds the C arm with emcc and the Rust arm with cargo,
and compares every MDR and IQM answer and the twelve `tr.pc`
counters for 200,000 random views (four or five planes, axial and
slanted), poses (rotated, scaled, far away), and three frames,
once as an MDR (frames strided by 0 to 3 bones, at an offset after
the header, bones as garbage) and once as an IQM (the same boxes;
one in twenty without boxes), with `r_nocull` and frame/old frame
choices. Case generation in `drive.rs` mirrors `driver.c` exactly.
Every answer must occur for both formats.

`--negative-test`: a library that sees everything (fault 12, the
old `stub.c` semantics) and 11 faults (faults 1-11 in `drive.rs`,
the old `faults.c` semantics: balls asked for IQM, balls never
asked for MDR, old frame's ball or box ignored, `r_nocull`, far
plane, center or radius lost in the MDR copy, a box corner lost,
the counters of an agreed clip or a box answer) must be caught,
against a fresh C run of 20,000 queries.

The seeded demo and the packs have no MDR or IQM models, so nothing
else reaches this code. Limit: frames out of range are not tried
(the callers clamp them first).
