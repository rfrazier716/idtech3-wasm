# Fog coordinates

Provisional check for `RB_CalcFogTexCoords` (`renderergl2/tr_shade_calc.c`): the (s, t) of a
fog at each vertex of a batch (used to fade flares). Answered by `render::Fog::coords` through
`idt3_rs_fog_coords` (`binder/src/fog.rs`). The C body stays as the reference under `IDT3_C_FOG`.

`check.py` cuts the function out of `tr_shade_calc.c`, builds it twice (C reference, product
text asking Rust) with emcc, and compares s and t bit for bit for random batches (fog with and
without a surface, eye inside and outside, points above and below the fog plane, infinity, NaN).

`--negative-test`: a library that writes zeros, and 10 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
