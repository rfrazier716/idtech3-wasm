# sky-point

Provisional check for the sky box points: `render::SkyPoint` (called through
`binder/src/sky.rs`, `idt3_rs_sky_point`) against `MakeSkyVec` of
`renderergl2/tr_sky.c`, built natively. Seeded sides, grid positions (on the
grid and beyond the sides), far planes and seam edges; the point and the
picture coordinate are compared bit for bit. `--negative-test` shows five
faults and a stub are caught.

    python3 harness/checks/sky-point/check.py --negative-test
