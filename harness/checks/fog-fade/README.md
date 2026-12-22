# Fog fade check

`render::Density::fade` (`rust/render/src/fog.rs`, through `binder/src/fog.rs`)
against `RB_CalcModulateColorsByFog` and `R_FogFactor` of `renderergl2`: how much
of a surface's color the fog takes, from the fog's (s, t) at each vertex.

`check.py` cuts the C function (kept under `IDT3_C_FOGFADE`) and `R_FogFactor`
out of the sources, builds the C and the product's text with emcc into one module
with the Rust library, and compares the colors byte for byte for 200,000 seeded
cases (s short of the fog, inside, past the table's end; t above, cut and below
the surface; infinity, NaN, zero, edge values), with a sentinel after the batch.
`--negative-test`: a library that fades nothing and 7 faults, all caught.

Quirks kept: alpha is not touched; bytes are scaled in single precision and cut,
not rounded; the table is read at `(int)(s * 255)` after s is clamped to 1, with
s measured in eighths; `1/512` is taken off s in double precision.
