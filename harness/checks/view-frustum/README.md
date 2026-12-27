# View frustum

Checks `render::bounding_planes` (the four side planes of a camera's view pyramid and
the far plane; behind `R_SetupFrustum` in `engine/code/renderergl2/tr_main.c`),
driven natively through `drive.rs`, against the C text, which
stays in `tr_main.c` as the reference: the product compiles `tr_main.c` with
`IDT3_RUST_FRUSTUM` (`renderer_gl2.cmake`), every other build of it (the world and
door visibility checks) keeps the C. Every view (world, mirrors, shadow and cubemap
passes) takes its culling planes from this.

`check.py` cuts the C text of the function out of `tr_main.c`, builds that arm with
emcc, builds `drive.rs` as a native binary calling `render::bounding_planes` directly
(with the copy into the view and the far flag the C glue made reproduced there), and
compares the lines both print: normals, distances, type, sign bits, pad bytes, the far
flag and the untouched fourth plane slot bit for bit for 200,000
random views: centered and off-center lenses, stereo shifts, with and without a
far limit, zero, NaN and infinity. Every kind must occur. Case generation in
`drive.rs` mirrors `driver.c` exactly, including `AnglesToAxis`.

`python3 check.py --negative-test` also runs a library that finds nothing
(fault 9, the `stub.c` semantics in `drive.rs`) and eight faults (the `faults.c`
semantics in `drive.rs`): stereo ignored, lens
sides exchanged, far plane dropped, a distance or a sign bit or a part wrong, far
side flipped; all must be caught.

Quirks kept: a lens that is symmetric and unshifted uses its own simpler formulas
(the results differ in the last bit from the general ones); the far plane's normal
is the forward axis negated, so -0 where forward has 0.
