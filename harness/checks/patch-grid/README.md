# Curved patch grids

Checks `render::PatchGrid::subdivide` and `render::mesh_normals` (cutting a map's
curved patch into a grid on load: columns and rows added where a curve bends more
than `r_subdivisions`, points moved onto their curves, straight lines dropped, the
grid laid on its side when taller than wide, and the normal of every vertex; behind
`R_SubdividePatchToGrid` and `MakeMeshNormals` in
`engine/code/renderergl2/tr_curve.c`) against the C text, which stays in
`tr_curve.c` as the reference (built without `IDT3_RUST_CURVE`, which the product
sets in `renderer_gl2.cmake`).

`check.py` builds the C reference text of `tr_curve.c` with emcc, against a
cut-down `tr_local.h` (this directory). The C arm writes each case's control
points bit for bit to a stream (its generation uses cos/sin, so it is not
mirrored) and prints a hash of every compared field; the Rust arm is `drive.rs`,
calling `render::PatchGrid::subdivide` and `render::mesh_normals` natively and
doing the same work the product text around the crate does (indexes, tangents,
bounds, the inserted line; E5 re-root). Grids are compared through those hashes
(sides, every vertex, line errors, indexes, bounds; all NaN equal) on 20,000
random patches: flat and bent sheets, cylinders that wrap, random points, points
on top of each other, everything in one place, occasional NaN; six
`r_subdivisions` values; up to the 65 x 65 limit. After each, a column or row is
inserted as stitching does (`R_GridInsertColumn`/`Row`, normals from Rust) and the
grids compared again, without the light direction of the new line (C leaves stack
garbage there). Every kind of case must occur. Tangents come from a stand-in for
`R_CalcTangentVectors` (checked by `tangent-frame`), which stays in C and is
mirrored in `drive.rs`.

`python3 check.py --negative-test` also runs a library that cuts nothing
(fault 11 in `drive.rs`, `stub.c` semantics) and ten faults on the Rust side
(faults 1-10 in `drive.rs`, `faults.c` semantics); all must be caught.

Quirks kept: errors are written at the place a line had when measured and not
shifted when columns are added later; a straight line right after a dropped one is
not looked at; added points get zero light direction (normal and tangent are made
again); NaN distances count as "meets" for wrapping and as long enough for normals;
normals are packed rounding away from zero. Sides must be odd and at least 3, as
map compilers write them (C divides by zero on a side of 1).
