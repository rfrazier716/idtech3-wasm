# Entity culling oracle (fix-plan 6.10)

`R_CullBox`, `R_CullLocalBox`, `R_CullPointAndRadiusEx` and
`R_CullLocalPointAndRadius` of `tr_main.c`: `rust/render/src/cull.rs` through
`binder/src/cull.rs`, against the C bodies kept as reference (`IDT3_C_CULL`).

`driver.c` links `tr_main.c` and asks, for 200,000 random views, a box and a
ball in world space and in a model's space. Views have 4 or 5 planes (slanted
and axial normals, all `PLANE_NON_AXIAL` as `R_SetupFrustum` sets them);
poses are rotations or scaled; coordinates sometimes lie beyond
`ClearBounds`' 99999, and `r_nocull` is on one query in ten. Every hundred
answers a line prints a running hash.

```
.venv/bin/python harness/oracles/entity-culling/check.py [--negative-test]
```

Result, 2026-12-22: 2003 lines, 0 differences. A library that always says In,
and each of 16 faults in `faults.c` (far plane dropped, box shrunk to its
center, Clip as In, Out as Clip, `r_nocull` ignored, origin dropped,
transposed axes, ball shrunk, for the box and the ball alike) are caught.

Not covered: the combination of two frames in `R_CullModel`, `R_CullMDR` and
`R_CullIQM`, which is still C.
