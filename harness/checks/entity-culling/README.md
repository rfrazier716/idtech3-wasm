# Entity culling check (fix-plan 6.10)

`R_CullBox`, `R_CullLocalBox`, `R_CullPointAndRadiusEx` and
`R_CullLocalPointAndRadius` of `tr_main.c`: `render::Frustum` in
`rust/render/src/cull.rs`, driven natively by `drive.rs` (E5
re-root), against the C bodies kept as reference (`IDT3_C_CULL`).

`check.py` builds the C arm with emcc and the Rust arm with cargo,
and compares the five answers of every one of 200,000 random views,
a box and a ball in world space and in a model's space, plus the
ball asked against a shorter plane list. Views have 4 or 5 planes
(slanted and axial normals, all `PLANE_NON_AXIAL` as
`R_SetupFrustum` sets them); poses are rotations or scaled;
coordinates sometimes lie beyond `ClearBounds`' 99999, and
`r_nocull` is on one query in ten. Case generation in `drive.rs`
mirrors `driver.c` exactly. Every answer must occur for boxes and
for balls.

```
.venv/bin/python harness/checks/entity-culling/check.py [--negative-test]
```

`--negative-test`: a library that always says In (fault 17, the old
`stub.c` semantics) and each of 16 faults (faults 1-16 in
`drive.rs`, the old `faults.c` semantics: far plane dropped, box
shrunk to its center, Clip as In, Out as Clip, `r_nocull` ignored,
origin dropped, transposed axes, ball shrunk, for the box and the
ball alike) must be caught, against a fresh C run of 20,000
queries.

Not covered: the combination of two frames in `R_CullModel`,
`R_CullMDR` and `R_CullIQM`, which the model-culling and
skeletal-culling checks cover.
