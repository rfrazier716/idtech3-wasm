# Vertex deform check

`render::Deform` (`rust/render/src/deform.rs`) against the per-vertex push of
`deformVertexes wave`, `bulge` and `move` in `renderergl2/tr_shade_calc.c`
(`RB_CalcDeformVertexes`, `RB_CalcBulgeVertexes`, `RB_CalcMoveVertexes`).

`check.py` extracts the real C functions (their bodies stay below the
`IDT3_RUST_DEFORM` early return as the reference) and builds them natively
behind `stand_in.h`. `driver.c` prints batches of 0 to 11 vertices (positions,
packed normals including -32768 and 32767, picture coordinates), a stage of
three magnitudes, five wave shapes, clocks negative, large and whole, and the
positions C leaves. `rust/render/examples/deform_check.rs` compares every float
bit for bit. `--negative-test`: seven faults and a library that moves nothing,
all caught.

Quirks kept: frequency zero moves every vertex by one wave value; the per-vertex
phase is the position sum times the spread; the bulge's table index is a
float constant times a double, truncated and wrapped; the fourth position float
is never touched; `deformVertexes normals` and the autosprite and text deforms
stay C.
