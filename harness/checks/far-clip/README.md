# Far clip

Provisional check for `R_SetFarClip` (`renderergl2/tr_main.c`): how far the depth of a view
reaches (the distance from the eye to the farthest corner of the box the visible surfaces fill,
or 2048 when no world is drawn). Answered by `render::far_clip`; C keeps the no-world case.
The C body stays as the reference under `IDT3_C_FARCLIP`.

`check.py` cuts the C `R_SetFarClip` out of `tr_main.c`, builds it with
emcc, and builds the Rust arm natively (`drive.rs`, calling
`render::far_clip` directly and applying the C shim's no-world case,
E5 re-root). It compares `zFar` bit for bit for 200,000 random views
(boxes with either corner order, eye inside and outside, infinity,
NaN, no-world views). Case generation in `drive.rs` mirrors
`driver.c` exactly.

`--negative-test`: a library that answers zero (fault 7, the old
`stub.c` semantics), and 6 faults (faults 1-6 in `drive.rs`, the old
`faults.c` semantics), must all be caught.

Run: `python3 check.py [--negative-test]`.
