# portal-view

Provisional check for portal and mirror views: rust/render `look_through`
(through `binder/src/portal.rs`, `idt3_rs_portal_view`) against
`R_GetPortalOrientations` in `engine/code/renderergl2/tr_main.c`, with
`PerpendicularVector` and `RotatePointAroundVector` of `q_math.c`.

The seeded demo has no portal or mirror, so the corpus pictures do not reach
this. The check feeds seeded surfaces (moved by an entity or not) and scenes of
portal entities near and far: mirrors (both origins equal), fixed, spinning and
swaying cameras, no entity at all. Every float of the answer (surface and
camera stance, where visibility is taken from) is compared bit for bit.

    python3 harness/checks/portal-view/check.py --negative-test

`--negative-test` breaks the Rust side six ways (mirror told apart wrongly,
clock off by a millisecond, entity range narrowed, entity order reversed, surface
axes swapped, mirror flag flipped) and runs a stub that finds no entity; each
must be caught.
