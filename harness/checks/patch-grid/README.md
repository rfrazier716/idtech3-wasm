# Curved patch grids

Checks `render::PatchGrid::subdivide` and `render::mesh_normals` (cutting a map's
curved patch into a grid on load: columns and rows added where a curve bends more
than `r_subdivisions`, points moved onto their curves, straight lines dropped, the
grid laid on its side when taller than wide, and the normal of every vertex; behind
`R_SubdividePatchToGrid` and `MakeMeshNormals` in
`engine/code/renderergl2/tr_curve.c`, through `binder/src/patch.rs`) against the C
text, which stays in `tr_curve.c` as the reference (built without `IDT3_RUST_CURVE`, which the product sets in `renderer_gl2.cmake`).

`check.py` builds `tr_curve.c` twice with emcc, the C reference and the product's
text that asks Rust, against a cut-down `tr_local.h` (this directory), and compares
grids bit for bit (sides, every vertex, line errors, indexes, bounds; all NaN equal)
on 20,000 random patches: flat and bent sheets, cylinders that wrap, random points,
points on top of each other, everything in one place, occasional NaN; six
`r_subdivisions` values; up to the 65 x 65 limit. After each, a column or row is
inserted as stitching does (`R_GridInsertColumn`/`Row`, normals from Rust) and the
grids compared again, without the light direction of the new line (C leaves stack
garbage there). Every kind of case must occur. Tangents come from a stand-in for
`R_CalcTangentVectors` (checked by `tangent-frame`), which stays in C.

`python3 check.py --negative-test` also runs a library that cuts nothing
(`stub.c`) and ten faults on the Rust side (`faults.c`, via `ld --wrap`); all must
be caught.

Quirks kept: errors are written at the place a line had when measured and not
shifted when columns are added later; a straight line right after a dropped one is
not looked at; added points get zero light direction (normal and tangent are made
again); NaN distances count as "meets" for wrapping and as long enough for normals;
normals are packed rounding away from zero. Sides must be odd and at least 3, as
map compilers write them (C divides by zero on a side of 1).
