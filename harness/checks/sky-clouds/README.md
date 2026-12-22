# sky-clouds

Provisional check for the sky cloud layers: `render::SkyReach::clouds`
(called through `binder/src/sky.rs`, `idt3_rs_sky_clouds`) against
`FillCloudBox` (with `FillCloudySkySide` and `MakeSkyVec`) of
`renderergl2/tr_sky.c`, built natively. Seeded reaches (untouched, empty, on
the grid, inside and beyond the sides), eyes, far planes, batch fill levels
(including exactly at the vertex limit) and sequences of layers; the
vertices, cloud coordinates, triangles, the widened reach left for the next
layer and the full-batch error are compared bit for bit. `--negative-test`
shows five faults and a stub are caught.

    python3 harness/checks/sky-clouds/check.py --negative-test
