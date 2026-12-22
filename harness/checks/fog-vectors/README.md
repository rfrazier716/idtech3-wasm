# Fog vectors

Provisional check for `ComputeFogValues` (`renderergl2/tr_shade.c`): the distance and depth
vectors and the eye's depth of a surface's fog, handed to the shader. Answered by
`render::Fog::vectors` through `idt3_rs_fog_values` (`binder/src/fog.rs`). The C body stays as
the reference under `IDT3_C_FOG`.

`check.py` cuts `ComputeFogValues` out of `tr_shade.c`, builds it twice (C reference, product
text asking Rust) with emcc, and compares the vectors bit for bit for 200,000 random cases
(fog with and without a surface, no fog, infinity, NaN), including that what the C leaves
unwritten stays unwritten.

`--negative-test`: a library that writes zeros, and 9 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
