# View projection

Checks `render::set_sides` and `render::set_depth` (the perspective matrix of a view and
its depth rows, including the tilted near plane of a portal view; behind
`R_SetupProjection` and `R_SetupProjectionZ` in `engine/code/renderergl2/tr_main.c`),
driven natively through `drive.rs`, against the C text, which
stays in `tr_main.c` as the reference: the product compiles `tr_main.c` with
`IDT3_RUST_PROJECTION` (`renderer_gl2.cmake`), every other build of it keeps the C.

`check.py` cuts the C text of the functions out of `tr_main.c`, builds that arm with
emcc, builds `drive.rs` as a native binary calling the crate directly (with the stereo
scaling, trigonometry and frustum hand-on the C glue made reproduced there), and
compares the lines both print: all 16 matrix entries (those the
functions do not write start as a marker), the frustum call count and the arguments
handed on to `R_SetupFrustum`,
bit for bit, for 200,000 random views: mono and stereo, ordinary and portal, with and
without frustum, zero, NaN and infinity. Case generation in `drive.rs` mirrors
`driver.c` exactly, including `AnglesToAxis`.

`python3 check.py --negative-test` also runs a library that writes nothing
(fault 12, the `stub.c` semantics in `drive.rs`) and eleven faults (the `faults.c`
semantics in `drive.rs`); all must be caught.

Quirks kept: the trigonometry runs in double before it is rounded to float, in the
glue both arms reproduce;
the sign used by the oblique clip is 0 for zero (either sign) and -1 for not a number;
a portal view's depth step reads the entries the sides step wrote, so the order matters.
