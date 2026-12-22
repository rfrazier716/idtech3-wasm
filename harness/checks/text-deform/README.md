# text-deform

Provisional check for `deformVertexes text0`..`text7`: rust/render
`Lettering` (through `binder/src/lettering.rs`, `idt3_rs_lettering`) against
`DeformText` in `engine/code/renderergl2/tr_shade_calc.c`. A sign surface
with such a material is drawn as a row of characters spelling the scene's
Nth text (`refdef_t.text`, set by the guest). The quads' batching is the
quad-batch check's.

No map of the gate's pack uses a text deform, so the corpus pictures cannot
observe it; this check covers it: upright and arbitrary signs, small to huge,
signed zeros, packed normals, and texts that are empty, only spaces, 32
characters long, or use every byte value (the sheet cell comes from the
unsigned byte), compared bit for bit, including the rounding that adds up as
each place is stepped from the last.

`check.py` extracts the real C function, builds it natively behind
`stand_in.h`, and compares each quad's centre, half extents, color and sheet
cell with Rust fed the same input.

    .venv/bin/python harness/checks/text-deform/check.py --negative-test

`--negative-test` breaks the Rust side six ways (places computed from the
first instead of stepped, spaces drawn, sheet row and column swapped, full
height instead of half, row running the wrong way, bytes read as signed) and
runs a stub that draws nothing; each must be caught.
