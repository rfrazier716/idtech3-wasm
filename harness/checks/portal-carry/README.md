# Portal carry

Provisional check for the stance transfer of a portal or mirror view (`R_CarryView` in
`renderergl2/tr_main.c`, from `R_MirrorViewBySurface`): the new eye, its three axes and the
portal plane. Answered by `render::carried`, driven natively through `drive.rs`. The C
(`R_MirrorPoint`, `R_MirrorVector`) stays as the reference under `IDT3_C_MIRROR`.

`check.py` cuts the C function and the two helpers out of `tr_main.c`, builds that arm with
emcc, builds `drive.rs` as a native binary calling `render::carried` directly, and compares
the lines both print bit for bit for 200,000 random views (mirrors with surface and camera
alike, infinity, NaN, zero), including the plane type and sign bits and that nothing else
in the view changes. Case generation in `drive.rs` mirrors `driver.c` exactly.

`--negative-test`: a library that writes nothing (fault 9, the `stub.c` semantics in
`drive.rs`), and 8 faults (the `faults.c` semantics in `drive.rs`), must all be caught.

Run: `python3 check.py [--negative-test]`.
