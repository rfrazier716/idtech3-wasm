# View projection

Checks `render::set_sides` and `render::set_depth` (the perspective matrix of a view and
its depth rows, including the tilted near plane of a portal view; behind
`R_SetupProjection` and `R_SetupProjectionZ` in `engine/code/renderergl2/tr_main.c`,
through `binder/src/projection.rs` and `tr_projection_rust.c`) against the C text, which
stays in `tr_main.c` as the reference: the product compiles `tr_main.c` with
`IDT3_RUST_PROJECTION` (`renderer_gl2.cmake`), every other build of it keeps the C.

`check.py` cuts both texts out of `tr_main.c` and `tr_projection_rust.c` and builds them with
emcc into one module with the Rust library. It compares all 16 matrix entries (those the
functions do not write start as a marker) and the arguments handed on to `R_SetupFrustum`,
bit for bit, for 200,000 random views: mono and stereo, ordinary and portal, with and
without frustum, zero, NaN and infinity.

`python3 check.py --negative-test` also runs a library that writes nothing (`stub.c`) and
eleven faults (`faults.c`, via `ld --wrap`); all must be caught.

Quirks kept: the trigonometry stays in C and runs in double before it is rounded to float;
the sign used by the oblique clip is 0 for zero (either sign) and -1 for not a number;
a portal view's depth step reads the entries the sides step wrote, so the order matters.
