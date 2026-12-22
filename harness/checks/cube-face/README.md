# Cube face

Provisional check for `CubeFaceAxes` (`renderergl2/tr_main.c`): which way each of the six sides of
a cube map looks (forward, right, up), shared by light cube maps (`R_RenderDlightCubemaps`) and
probes (`R_RenderCubemapSide`). Answered by `render::cube_face` through `idt3_rs_cube_face`
(`binder/src/cubeface.rs`). The C table stays as the reference under `IDT3_C_CUBEFACE`.

`check.py` cuts `CubeFaceAxes` out of `tr_main.c`, builds it twice (C reference, product text
asking Rust) with emcc, and compares the axes bit for bit for sides -8 to 15; the axes hold a
marker first, so a side that has no answer has to leave them alone, as C does.

`--negative-test`: a library that answers nothing, and 6 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
