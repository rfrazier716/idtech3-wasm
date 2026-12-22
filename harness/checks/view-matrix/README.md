# View matrix

Provisional check for `R_RotateForViewer` (`renderergl2/tr_main.c`): the modelview matrix
of a view's camera (world space to OpenGL's eye space). It is answered by
`render::Camera::world_to_eye` through `idt3_rs_view_matrix` (`binder/src/viewpoint.rs`);
C keeps resetting `tr.or` and copying it to the view's `world`. The C body stays as the
reference under `IDT3_C_VIEWPOINT`.

`check.py` cuts `s_flipMatrix`, `myGlMultMatrix` and `R_RotateForViewer` out of
`tr_main.c`, builds the function twice (C reference, product text asking Rust) with emcc,
and compares `tr.or` and the view's world orientation bit for bit for 200,000 random
cameras (infinity, NaN, axis-aligned ones).

`--negative-test`: a library that returns a zero matrix, and 8 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
