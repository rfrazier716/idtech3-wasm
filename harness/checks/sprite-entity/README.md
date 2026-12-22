# sprite-entity

Provisional check for sprite entities (RT_SPRITE: explosion puffs, smoke,
flashes): rust/render `Viewer::billboard` (through `binder/src/sprite.rs`,
`idt3_rs_sprite_quad`) against `RB_SurfaceSprite` in
`engine/code/renderergl2/tr_surface.c`. The quad's batching is the
quad-batch check's.

The seeded demo draws unturned sprites in an unmirrored view, so the corpus
pictures observe the common path; this check adds what they cannot reach:
rotated sprites (zero and negative zero, quarter turns, huge angles), mirror
views (left subtracted from zero, so a zero stays positive), signed-zero radii,
and every byte color, compared bit for bit.

`check.py` extracts the real C function, builds it natively behind
`stand_in.h`, and compares origin, half extents and color with Rust fed the
same input; both sides use the platform's double precision sine and cosine,
as the product does (musl through the binder's `sin`/`cos` seams).

    .venv/bin/python harness/checks/sprite-entity/check.py --negative-test

`--negative-test` breaks the Rust side six ways (mirror ignored, mirror by
negation, radians kept in double precision, turn direction flipped, color
divided by 255 instead of scaled by its reciprocal, half extents swapped) and
runs a stub that hands back an empty quad; each must be caught.
