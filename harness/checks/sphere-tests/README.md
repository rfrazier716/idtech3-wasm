# Spheres

Checks the two ball helpers of the renderer: whether two balls overlap
(`SpheresIntersect`) and the ball that holds two (`BoundingSphereOfSpheres`),
`render::Ball::touches` / `render::Ball::around` in `rust/render`, driven
natively by `drive.rs` (E5 re-root), against the C text that stays in
`engine/code/renderergl2/tr_extramath.c` without `IDT3_RUST_SPHERES` as the
reference. The renderer asks them for each surface lit by a dynamic light
or in a shadow's reach, and when it joins player shadows.

`check.py` builds the C arm with emcc, builds `drive.rs` with cargo, and
compares 100,000 random cases, floats as bits (NaN as `nan`): near and far,
touching exactly, the same place, zero and negative reaches, and places and
reaches that are not numbers. Case generation in `drive.rs` mirrors
`driver.c` exactly. The holding ball starts from a sentinel, so a library
that writes nothing leaves it standing.

`python3 check.py --negative-test` also runs a library that does nothing
(fault 9, `stub.c` semantics in `drive.rs`) and eight faults (`faults.c`
semantics in `drive.rs`); all must be caught.

Quirks kept: touching counts; a negative reach squares like a positive one; the
holding ball's reach is half the distance plus the larger reach (not the
smallest ball) and the larger is chosen by `>` so a reach that is not a number
loses; a number-less place or reach touches nothing.

Run: `python3 check.py [--negative-test]`.
