# Model level of detail

Checks `render::Detail` (which level of detail an MD3 or MDR model is drawn at,
behind `R_ComputeLOD` in `engine/code/renderergl2/tr_mesh.c`) against the C
`R_ComputeLOD` and `ProjectRadius`, which stay in `tr_mesh.c` as the reference
(`IDT3_C_LOD`).

`check.py` cuts the C `R_ComputeLOD` text and `ProjectRadius` out of `tr_mesh.c`
and builds them with emcc, so `ri.ftol` is the Wasm build's `lrintf` (ties to
even; out of range saturates, as the Wasm conversion does); the Rust arm is
`drive.rs`, calling `render::Detail::level` natively with case generation
mirroring `driver.c` exactly (E5 re-root). It compares
the level for 200,000 seeded cases: MD3 and MDR frames (0 to 3 bones), 0 to 8
levels, views as `R_SetupProjection` makes them and odd matrices, models behind
the eye, on the eye plane and without size, NaN and infinity in bounds,
positions and matrices, `r_lodscale` from -5 to 40 (above 20 counts as 20) and
`r_lodbias` up to ±100,000. Every level and "behind the eye" must occur.

`python3 check.py --negative-test` also runs a library that always answers 0
(fault 12 in `drive.rs`, `stub.c` semantics) and eleven faults on the Rust side
(faults 1-11 in `drive.rs`, `faults.c` semantics: bias ignored, scale halved,
eye at the origin, looking backwards, matrix transposed, mins ignored, one level lost, one unit
farther, ball 1% larger, one level coarser, order reversed); all must be caught.

The quirks kept: a model with no size on screen (zero radius, or the eye plane,
like the view weapon) is drawn at the finest level, not the coarsest; the radius
is that of the bounds' farthest corner from the model's origin, not the frame's
own radius; rounding is to nearest, ties to even, as in the Wasm build.
