# Triangle surface frames

Checks `render::picture_axes` and `render::VertexFrame` (the direction the
picture's axes run across a triangle, and the tangent, bitangent and handedness
at a vertex; behind `R_CalcTexDirs` and `R_CalcTangentSpace` in
`engine/code/renderergl2/tr_main.c`, through `binder/src/tangent.rs`) against the
C text, which stays in `tr_main.c` as the reference (`IDT3_C_TANGENT`). MD3 models
get their vertex tangents from these when they load (`tr_model.c`).

`check.py` cuts both texts of the two functions out of `tr_main.c` and builds
them with emcc into one module with the Rust library. It compares results bit for
bit (all not-a-numbers equal) for 200,000 random triangles and vertices: pictures
of no area, corners on a line, exact grids, directions along the normal, zero
directions, NaN and infinity, with and without a bitangent. Every kind must occur.

`python3 check.py --negative-test` also runs a library that finds nothing
(`stub.c`) and twelve faults on the Rust side (`faults.c`, via `ld --wrap`): picture
or triangle corners swapped, axes exchanged, z mirrored, no area given a direction,
a part 0.01% off, normal reversed, handedness reversed or never mirrored,
bitangent flipped, tangent or bitangent parts swapped; all must be caught.

Quirks kept: a picture with no area gives zero directions, not a guess; a
tangent whose squared length underflows to zero is left as it is, not zeroed;
the handedness is -1 only when strictly below zero (NaN gives 1).
