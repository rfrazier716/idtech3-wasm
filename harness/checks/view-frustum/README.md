# View frustum

Checks `render::bounding_planes` (the four side planes of a camera's view pyramid and
the far plane; behind `R_SetupFrustum` in `engine/code/renderergl2/tr_main.c`,
through `binder/src/frustum.rs` and `tr_frustum_rust.c`) against the C text, which
stays in `tr_main.c` as the reference: the product compiles `tr_main.c` with
`IDT3_RUST_FRUSTUM` (`renderer_gl2.cmake`), every other build of it (the world and
door visibility checks) keeps the C. Every view (world, mirrors, shadow and cubemap
passes) takes its culling planes from this.

`check.py` cuts both texts of the function out of `tr_main.c` and
`tr_frustum_rust.c` and builds them with
emcc into one module with the Rust library. It compares normals, distances, sign
bits, the far flag and the untouched fourth plane slot bit for bit for 200,000
random views: centered and off-center lenses, stereo shifts, with and without a
far limit, zero, NaN and infinity. Every kind must occur.

`python3 check.py --negative-test` also runs a library that finds nothing
(`stub.c`) and eight faults (`faults.c`, via `ld --wrap`): stereo ignored, lens
sides exchanged, far plane dropped, a distance or a sign bit or a part wrong, far
side flipped; all must be caught.

Quirks kept: a lens that is symmetric and unshifted uses its own simpler formulas
(the results differ in the last bit from the general ones); the far plane's normal
is the forward axis negated, so -0 where forward has 0.
