# Fog fade check

`render::Density::fade` (`rust/render/src/fog.rs`, driven natively by `drive.rs`; E5
re-root) against `RB_CalcModulateColorsByFog` and `R_FogFactor` of `renderergl2`: how much
of a surface's color the fog takes, from the fog's (s, t) at each vertex.

`check.py` cuts the C function (kept under `IDT3_C_FOGFADE`) and `R_FogFactor` out of the
sources, builds that arm with emcc, builds `drive.rs` with cargo, and compares the colors
byte for byte for 200,000 seeded cases (s short of the fog, inside, past the table's end; t
above, cut and below the surface; infinity, NaN, zero, edge values), with a sentinel after
the batch. Case generation in `drive.rs` mirrors `driver.c` exactly, density table included.
`--negative-test`: a library that fades nothing (fault 8, `stub.c` semantics in `drive.rs`)
and 7 faults (`faults.c` semantics in `drive.rs`), all caught.

Quirks kept: alpha is not touched; bytes are scaled in single precision and cut,
not rounded; the table is read at `(int)(s * 255)` after s is clamped to 1, with
s measured in eighths; `1/512` is taken off s in double precision.
