# Fog coordinates

Provisional check for `RB_CalcFogTexCoords` (`renderergl2/tr_shade_calc.c`): the (s, t) of a
fog at each vertex of a batch (used to fade flares). Answered by `render::Fog::coords` in
`rust/render`, driven natively by `drive.rs` (E5 re-root). The C body stays as the reference
under `IDT3_C_FOG`.

`check.py` cuts the C function out of `tr_shade_calc.c`, builds that arm with emcc, builds
`drive.rs` with cargo, and compares s and t (and the sentinel past the batch) bit for bit for
200,000 random batches (fog with and without a surface, eye inside and outside, points above
and below the fog plane, infinity, NaN). Case generation in `drive.rs` mirrors `driver.c`
exactly.

`--negative-test`: a library that writes zeros (fault 11, `stub.c` semantics in `drive.rs`),
and 10 faults (`faults.c` semantics in `drive.rs`), must all be caught.

Run: `python3 check.py [--negative-test]`.
