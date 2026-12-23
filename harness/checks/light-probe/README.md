# Light probe

Checks which light probe (cube map) stands for a point: `render::nearest_probe`
behind `R_CubemapForPoint` (`engine/code/renderergl2/tr_light_rust.c`, through
`binder/src/light.rs`), against the C text, which stays in `tr_light.c` under
`IDT3_C_LIGHTING` as the reference. The renderer asks it for each lit surface and
reflective material of a map that has probes (`r_cubeMapping`).

`check.py` builds `tr_light.c` with emcc twice and compares the answer of 100,000
random cases: 0 to 40 probes, near and far (beyond the world's reach too), ties,
a point exactly on a probe, probes off, no probes, a negative count, and places
that are not numbers. Every kind of answer must occur.

`python3 check.py --negative-test` also runs a library that does nothing
(`stub.c`) and eight faults (`faults.c`, via `ld --wrap`); all must be caught.

Quirks kept: answers count from 1, 0 is none; the first of equally near probes
wins; a probe farther than the world is wide squared is never chosen; a place
that is not a number is never nearer.
