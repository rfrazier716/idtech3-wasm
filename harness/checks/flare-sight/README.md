# Flare sight

Provisional check for whether a flare point is wanted and where it lands (`R_FlareSighting` in
`renderergl2/tr_flares.c`, from `RB_AddFlare`): facing the viewer, on screen, window position,
eye depth and fade. Answered by `render::sight` through `idt3_rs_flare_sight`
(`binder/src/flare.rs`). The C (with `R_TransformModelToClip`, `R_TransformClipToWindow`) stays as
the reference under `IDT3_C_FLARE`.

`check.py` cuts the function and the two helpers out of the sources, builds the C and the product
text (asking Rust) with emcc, and compares bit for bit for 200,000 random views (with and without a
facing, infinity, NaN, zero), counting how many points are seen and how many are not wanted.

`--negative-test`: a library that always says no, and 8 faults through `ld --wrap`, must all be caught.

Run: `python3 check.py [--negative-test]`.
