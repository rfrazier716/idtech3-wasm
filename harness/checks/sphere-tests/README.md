# Spheres

Checks the two ball helpers of the renderer: whether two balls overlap
(`SpheresIntersect`) and the ball that holds two (`BoundingSphereOfSpheres`),
`render::Ball` behind `engine/code/renderergl2/tr_extramath.c` through
`binder/src/sphere.rs`, against the C text that stays there without `IDT3_RUST_SPHERES`
as the reference. The renderer asks them for each surface lit by a dynamic light
or in a shadow's reach, and when it joins player shadows.

`check.py` builds `tr_extramath.c` with emcc twice and compares 100,000 random
cases, floats as bits: near and far, touching exactly, the same place, zero and
negative reaches, and places and reaches that are not numbers.

`python3 check.py --negative-test` also runs a library that does nothing
(`stub.c`) and eight faults (`faults.c`, via `ld --wrap`); all must be caught.

Quirks kept: touching counts; a negative reach squares like a positive one; the
holding ball's reach is half the distance plus the larger reach (not the
smallest ball) and the larger is chosen by `>` so a reach that is not a number
loses; a number-less place or reach touches nothing.
