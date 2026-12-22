# sky-reach

Provisional check for the sky box reach: `render::SkyReach` (called through
`binder/src/sky.rs`, `idt3_rs_sky_reach`) against `AddSkyPolygon`,
`ClipSkyPolygon` and `RB_ClipSkyPolygons` of `renderergl2/tr_sky.c`, built
natively. Seeded triangle soups and viewers; the 24 floats (minimum and maximum
s and t of each of the six sides) are compared bit for bit, including sides
nothing reaches. `--negative-test` shows five faults and a stub are caught.

    python3 harness/checks/sky-reach/check.py --negative-test
