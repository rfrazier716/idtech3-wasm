# Entity placement

Provisional check for `R_RotateForEntity` (`renderergl2/tr_main.c`): the matrices that
carry a model's space to the world's and to the eye's, and where the viewer stands in
the model's space. They are answered by `render::Entity::seen_from` through
`idt3_rs_entity_seat` (`binder/src/placement.rs`); C copies the position and axes and
keeps the sprite case. The C body stays as the reference under `IDT3_C_PLACEMENT`.

`check.py` cuts `myGlMultMatrix` and `R_RotateForEntity` out of `tr_main.c`, builds the
function twice (C reference, product text asking Rust) with emcc, and compares the
whole orientation bit for bit for 200,000 random entities and views (scaled axes, zero
first axis, infinity, NaN, sprites).

`--negative-test`: a library that places everything at the origin, and 10 faults
through `ld --wrap` (`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
