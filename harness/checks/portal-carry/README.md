# Portal carry

Provisional check for the stance transfer of a portal or mirror view (`R_CarryView` in
`renderergl2/tr_main.c`, from `R_MirrorViewBySurface`): the new eye, its three axes and the
portal plane. Answered by `render::carried` through `idt3_rs_portal_carry`
(`binder/src/portal.rs`). The C (`R_MirrorPoint`, `R_MirrorVector`) stays as the reference under
`IDT3_C_MIRROR`.

`check.py` cuts the function and the two helpers out of `tr_main.c`, builds the C and the product
text (asking Rust) with emcc, and compares bit for bit for 200,000 random views (mirrors with
surface and camera alike, infinity, NaN, zero), including that nothing else in the view changes.

`--negative-test`: a library that writes nothing, and 8 faults through `ld --wrap`, must all be caught.

Run: `python3 check.py [--negative-test]`.
