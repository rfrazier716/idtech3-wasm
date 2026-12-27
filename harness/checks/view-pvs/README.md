# View PVS: Rust against tr_world.c R_inPVS

Fix-plan 6 ("`inPVS` returns values to guests and is checked
numerically"). cgame's `trap_R_inPVS` (`CG_R_INPVS`) is answered
from `rust/collision` (`collision::Space::sees`), driven natively
by `drive.rs` (E5 re-root), instead of the renderer. The points
are seeded with the map checksum from `rust/vfs`
(`vfs::block_checksum`), as `CM_LoadMap` seeded them.

```sh
.venv/bin/python harness/checks/view-pvs/check.py --negative-test
```

- **C:** `reference.c` is `R_PointInLeaf` + `R_inPVS` of
  `engine/code/renderergl2/tr_world.c` on the tree `cm_load.c` read
  from the same lumps, with the rows of `cm_test.c`
  `CM_ClusterPVS`, built with emcc by `check.py`.
- **Rust:** `drive.rs`, calling `rust/collision` (and `rust/vfs`
  for the checksum seed) directly.

On every real map of the packs, 384 points (on a 64-unit lattice,
which lies on the axial splits; on an 8-unit lattice; on half
units; anywhere; outside the map; on the world bounds) are each
asked about all 384, and every eye's answers are compared packed
as bits. Plus the error without a map, before load and after
clearing. Case generation in `drive.rs` mirrors `driver.c`
exactly.

Quirk kept: the renderer sends a point lying exactly on a split to
the back (`d > 0` goes front), where `CM_PointLeafnum` sends it to
the front. Fault 3 proves the lattice points hit that case.

Deliberate difference: a target outside the map (cluster -1) made
C read the byte before the row (`vis[-1]`); Rust answers "not
seen", and `reference.c` encodes that one line.

## Negative test

A do-nothing library (fault 6, the old `stub.c` semantics: a map
loads with checksum and bounds zero, nothing is seen) and 5 faults
(faults 1-5 in `drive.rs`, the old `faults.c` semantics:
everything seen, eye and target swapped, the collision tie rule,
outside counted as seen, no error without a map) must all change
the output, against a fresh C run.

Unchecked: unvised maps (all rows 0xff) and maps where the
renderer's world and the collision map differ (cgame loads both
from the same name).
