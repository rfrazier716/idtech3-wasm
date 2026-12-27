# View matrix

Provisional check for `R_RotateForViewer` (`renderergl2/tr_main.c`): the modelview matrix
of a view's camera (world space to OpenGL's eye space). It is answered by
`render::Camera::world_to_eye`, driven natively through `drive.rs`; the reset orientation
and the copy to the view's `world` that the C glue made are reproduced there. The C body
stays as the reference under `IDT3_C_VIEWPOINT`.

`check.py` cuts `s_flipMatrix`, `myGlMultMatrix` and the C `R_RotateForViewer` out of
`tr_main.c`, builds that arm with emcc, builds `drive.rs` as a native binary calling
`render::Camera::world_to_eye` directly, and compares the lines both print bit for bit for
200,000 random cameras (infinity, NaN, axis-aligned ones): the view origin, the model
matrix, and that the reset fields and the world copy are as they should be. Case
generation in `drive.rs` mirrors `driver.c` exactly.

`--negative-test`: a library that returns a zero matrix (fault 9, the `stub.c` semantics
in `drive.rs`), and 8 faults (the `faults.c` semantics in `drive.rs`), must all be caught.

Run: `python3 check.py [--negative-test]`.
