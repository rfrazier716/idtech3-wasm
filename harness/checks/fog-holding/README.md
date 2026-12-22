# Fog holding

Provisional check for which fog volume of the map a thing is drawn in: a sprite
(`R_SpriteFogNum`, `tr_main.c`), an MD3, MDR or IQM frame (`R_ComputeFogNum`, `tr_mesh.c`;
`R_MDRComputeFogNum`, `tr_animation.c`; `R_ComputeIQMFogNum`, `tr_model_iqm.c`) and a polygon
added to the scene (`RE_AddPolyToScene`, `tr_scene.c`). Answered by `render::fog_holding`
through `idt3_rs_fog_holding_ball/frame/poly` (`binder/src/fog.rs`). The C loops stay as the
reference under `IDT3_C_FOGNUM`.

`check.py` cuts the five functions out, builds the C and the product text (asking Rust) with
emcc, and compares the fog number for 200,000 random cases: overlapping volumes, sides that
touch exactly (a ball grazing a side is outside, a polygon's box touching it is inside), NaN
and infinity (a NaN ball is in the first volume, a NaN polygon corner never widens its box),
no world, no world model, crosshair sprites, IQM without bounds.

`--negative-test`: a library that finds no fog, and 8 faults through `ld --wrap`, must all be caught.

Run: `python3 check.py [--negative-test]`.
