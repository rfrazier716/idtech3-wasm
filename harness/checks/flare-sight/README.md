# Flare sight

Provisional check for whether a flare point is wanted and where it lands (`R_FlareSighting` in
`renderergl2/tr_flares.c`, from `RB_AddFlare`): facing the viewer, on screen, window position,
eye depth and fade. Answered by `render::sight` in `rust/render`, driven natively by
`drive.rs` (E5 re-root). The C (with `R_TransformModelToClip`, `R_TransformClipToWindow`) stays
as the reference under `IDT3_C_FLARE`.

`check.py` cuts the C function and the two helpers out of the sources, builds that arm with
emcc, builds `drive.rs` with cargo, and compares the answer and the four numbers bit for bit
(NaN as `nan`, the sentinel when not wanted) for 200,000 random views (with and without a
facing, infinity, NaN, zero), counting how many points are seen and how many are not wanted.
Case generation in `drive.rs` mirrors `driver.c` exactly.

`--negative-test`: a library that always says no (fault 9, `stub.c` semantics in `drive.rs`),
and 8 faults (`faults.c` semantics in `drive.rs`), must all be caught.

Run: `python3 check.py [--negative-test]`.
