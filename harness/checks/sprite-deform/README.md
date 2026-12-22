# Sprite deform check

`render::Viewer` (`rust/render/src/sprite.rs`) against the sprite deforms of
`renderergl2/tr_shade_calc.c`: `deformVertexes autosprite` (`AutospriteDeform`,
quads rebuilt as squares facing the viewer) and `deformVertexes autosprite2`
(`Autosprite2Deform`, quads pivoted about their long axis toward the viewer).

`check.py` extracts the real C functions (their bodies stay below the
`IDT3_RUST_SPRITE` early return as the reference), with `GlobalVectorToLocal`
and the `edgeVerts` table, and builds them natively behind `stand_in.h`.
`driver.c` prints batches of 0 to 40 vertices (partial trailing quads included)
made of any four points, one point, unit squares, parallelograms and long thin
beams; six triangle corners per quad in several drawing orders, turned round,
or random; viewer and entity axes, unit or not; world or entity batches,
mirrored or not, with stretched, zero or plain entity axes. For autosprite the
frames C stamps (centre, left, up) are recorded, for autosprite2 the positions
C leaves. `rust/render/examples/sprite_check.rs` compares every float bit for
bit. `--negative-test`: seven faults and a library that does nothing, all
caught.

Quirks kept: a trailing partial quad is still turned, from the stale vertices
after it (C rounds the count up to whole quads); the radius is the first
corner's distance from the centre times 0.707; in a mirror the left is
subtracted from zero (a zero stays positive); an entity with stretched axes
shrinks the sprite by its first axis's length, or to nothing when that axis is
zero; autosprite2 takes the two shortest edges (ties keep the earlier edge,
starting from 999999) and flips an edge that its triangles draw in its own
order; a quad with no length keeps its signed zeros. The warnings about odd
counts and the quad stamping stay C.
