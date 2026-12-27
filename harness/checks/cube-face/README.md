# Cube face

Provisional check for `CubeFaceAxes` (`renderergl2/tr_main.c`): which way each of the six sides of
a cube map looks (forward, right, up), shared by light cube maps (`R_RenderDlightCubemaps`) and
probes (`R_RenderCubemapSide`). Answered by `render::cube_face`. The C table stays as the
reference under `IDT3_C_CUBEFACE`.

`check.py` cuts the C `CubeFaceAxes` out of `tr_main.c`, builds it with
emcc, and builds the Rust arm natively (`drive.rs`, calling
`render::cube_face` directly, E5 re-root). It compares the axes bit for
bit for sides -8 to 15; the axes hold a marker first, so a side that
has no answer has to leave them alone, as C does. Case generation in
`drive.rs` mirrors `driver.c` exactly.

`--negative-test`: a library that answers nothing (fault 7, the old
`stub.c` semantics), and 6 faults (faults 1-6 in `drive.rs`, the old
`faults.c` semantics), must all be caught.

Run: `python3 check.py [--negative-test]`.
