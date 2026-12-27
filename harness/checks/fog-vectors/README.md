# Fog vectors

Provisional check for `ComputeFogValues` (`renderergl2/tr_shade.c`): the distance and depth
vectors and the eye's depth of a surface's fog, handed to the shader. Answered by
`render::Fog::vectors` in `rust/render`, driven natively by `drive.rs` (E5 re-root). The C
body stays as the reference under `IDT3_C_FOG`.

`check.py` cuts the C function out of `tr_shade.c`, builds that arm with emcc, builds
`drive.rs` with cargo, and compares the vectors bit for bit for 200,000 random cases (fog
with and without a surface, no fog, infinity, NaN), including that what the C leaves
unwritten stays unwritten (sentinels print unchanged). Case generation in `drive.rs`
mirrors `driver.c` exactly.

`--negative-test`: a library that writes zeros (fault 10, `stub.c` semantics in `drive.rs`),
and 9 faults (`faults.c` semantics in `drive.rs`), must all be caught.

Run: `python3 check.py [--negative-test]`.
