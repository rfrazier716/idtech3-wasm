# Triangle surface frames

Checks `render::picture_axes` and `render::VertexFrame` (the direction the
picture's axes run across a triangle, and the tangent, bitangent and handedness
at a vertex; behind `R_CalcTexDirs` and `R_CalcTangentSpace` in
`engine/code/renderergl2/tr_main.c`), driven natively through `drive.rs`, against the
C text, which stays in `tr_main.c` as the reference (`IDT3_C_TANGENT`). MD3 models
get their vertex tangents from these when they load (`tr_model.c`).

`check.py` cuts the C texts of the two functions out of `tr_main.c`, builds that arm
with emcc, builds `drive.rs` as a native binary calling the crate directly, and
compares the lines both print bit for bit (all not-a-numbers equal) for 200,000 random
triangles and vertices: pictures of no area, corners on a line, exact grids, directions
along the normal, zero directions, NaN and infinity, with and without a bitangent.
Every kind must occur. Case generation in `drive.rs` mirrors `driver.c` exactly, with
the frame inputs taken from the clean axes as the C side supplied them before.

`python3 check.py --negative-test` also runs a library that finds nothing
(fault 13, the `stub.c` semantics in `drive.rs`) and twelve faults on the Rust side
(the `faults.c` semantics in `drive.rs`): picture or triangle corners swapped, axes
exchanged, z mirrored, no area given a direction, a part 0.01% off, normal reversed,
handedness reversed or never mirrored, bitangent flipped, tangent or bitangent parts
swapped; all must be caught.

Quirks kept: a picture with no area gives zero directions, not a guess; a
tangent whose squared length underflows to zero is left as it is, not zeroed;
the handedness is -1 only when strictly below zero (NaN gives 1).
