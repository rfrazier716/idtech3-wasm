# Light probe

Checks which light probe (cube map) stands for a point: `render::nearest_probe`
in `rust/render`, driven natively by `drive.rs` (E5 re-root), against the C
`R_CubemapForPoint`, which stays in `engine/code/renderergl2/tr_light.c` under
`IDT3_C_LIGHTING` as the reference. The renderer asks it for each lit surface and
reflective material of a map that has probes (`r_cubeMapping`). The gate around
the crate (probes off, or a count not above zero, answers 0) and the reach
(the world size squared) are made in `drive.rs` as the C glue made them.

`check.py` builds the C arm with emcc, builds `drive.rs` with cargo, and
compares the answer of 100,000 random cases: 0 to 40 probes, near and far
(beyond the world's reach too), ties, a point exactly on a probe, probes off,
no probes, a negative count, and places that are not numbers. Every kind of
answer must occur. Case generation in `drive.rs` mirrors `driver.c` exactly.

`python3 check.py --negative-test` also runs a library that does nothing
(fault 9, `stub.c` semantics in `drive.rs`) and eight faults (`faults.c`
semantics in `drive.rs`; fault 6 reads the probes at a stride 4 bytes short
over the layout `driver.c` sets up); all must be caught.

Quirks kept: answers count from 1, 0 is none; the first of equally near probes
wins; a probe farther than the world is wide squared is never chosen; a place
that is not a number is never nearer.

Run: `python3 check.py [--negative-test]`.
