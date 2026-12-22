# Far clip

Provisional check for `R_SetFarClip` (`renderergl2/tr_main.c`): how far the depth of a view
reaches (the distance from the eye to the farthest corner of the box the visible surfaces fill,
or 2048 when no world is drawn). Answered by `render::far_clip` through `idt3_rs_far_clip`
(`binder/src/farclip.rs`); C keeps the no-world case. The C body stays as the reference under
`IDT3_C_FARCLIP`.

`check.py` cuts `R_SetFarClip` out of `tr_main.c`, builds it twice (C reference, product text
asking Rust) with emcc, and compares `zFar` bit for bit for 200,000 random views (boxes with
either corner order, eye inside and outside, infinity, NaN, no-world views).

`--negative-test`: a library that answers zero, and 6 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
