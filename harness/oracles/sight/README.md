# Sight oracle (fix-plan 6.7)

`inPVS` (`CG_R_INPVS`): whether a second point is in the potentially visible
set of the first. Rust: `rust/render/src/sight.rs`, `binder/src/sight.rs`,
`engine/code/renderergl2/tr_sight_rust.c`. Reference: `R_PointInLeaf` and
`R_inPVS`, cut out of the unchanged `tr_world.c` and compiled natively with
`driver.c` (which builds the tree as `R_LoadNodesAndLeafs` and the rows as
`cm_load.c`/`CM_ClusterPVS` do).

    .venv/bin/python harness/oracles/sight/check.py --negative-test

Every map of the harness pack (`--all-packs`: all packs), 20,000 pairs of
points each: in clusters, anywhere in and around the world, exactly on planes
of the tree, NaN, infinities, far outside. Clusters of both points and the
answer must be equal. `--negative-test` mutates `sight.rs` one fault at a
time (a Sight that does nothing, on-plane counted as in front, sides swapped,
plane distance added, bit order, wrong byte, sees everything, wrong root) and
each must be caught.

Quirks kept: a point on a plane or NaN goes behind it; a first point outside
every cluster (-1) uses collision's first row, as `CM_ClusterPVS` does.

Intentional difference: a second point outside every cluster. C reads the
byte before the row (`vis[-1]`, undefined); Rust answers "not visible". The
oracle skips the answer for those pairs and still compares both clusters.
Also: with no world loaded C raised `R_PointInLeaf: bad model`, kept; a map
whose tree refers to missing entries gives a warning and "not visible"
instead of a crash.
