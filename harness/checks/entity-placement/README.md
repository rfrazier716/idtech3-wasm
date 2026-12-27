# Entity placement

Provisional check for `R_RotateForEntity` (`renderergl2/tr_main.c`): the matrices that
carry a model's space to the world's and to the eye's, and where the viewer stands in
the model's space. They are answered by `render::Entity::seen_from`; C copies the
position and axes and keeps the sprite case. The C body stays as the reference under
`IDT3_C_PLACEMENT`.

`check.py` cuts `myGlMultMatrix` and the C `R_RotateForEntity` out of
`tr_main.c`, builds them with emcc, and builds the Rust arm natively
(`drive.rs`, calling `render::Entity::seen_from` directly and applying
the C shim's copy and sprite case, E5 re-root). It compares the whole
orientation bit for bit for 200,000 random entities and views (scaled
axes, zero first axis, infinity, NaN, sprites). Case generation in
`drive.rs` mirrors `driver.c` exactly.

`--negative-test`: a library that places everything at the origin
(fault 11, the old `stub.c` semantics), and 10 faults (faults 1-10 in
`drive.rs`, the old `faults.c` semantics), must all be caught.

Run: `python3 check.py [--negative-test]`.
