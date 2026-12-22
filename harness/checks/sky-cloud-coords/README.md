# sky-cloud-coords

Provisional check for the cloud coordinate table of a sky material:
`render::cloud_coords` (called through `binder/src/sky.rs`,
`idt3_rs_sky_cloud_coords`) against `R_InitSkyTexCoords` (with `MakeSkyVec`) of
`renderergl2/tr_sky.c`, built natively. Seeded cloud heights (128, 0, 512 and
random); all 972 coordinates per height are compared bit for bit.
`--negative-test` shows five faults and a stub are caught.

    python3 harness/checks/sky-cloud-coords/check.py --negative-test
