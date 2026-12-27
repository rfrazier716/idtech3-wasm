# Overbright colour

Provisional check for how bright stored light is made (`renderergl2/tr_bsp.c`:
`R_ColorShiftLightingBytes` for lightmap and light grid bytes, `R_ColorShiftLightingFloats` for
float colours). Answered by `render::Overbright`; C passes the step
(`r_mapOverBrightBits` minus `tr.overbrightBits`). The product opts in with
`IDT3_RUST_OVERBRIGHT`; without it the C stays as the reference.

The seeded demo's lightmaps are loaded before the first sample and only their rendering is
observed, so a wrong shift would show only as a vague brightness change; this check sees it.

`check.py` cuts the C reference functions out of `tr_bsp.c` and builds them with
emcc; the Rust arm is `drive.rs`, calling `render::Overbright` natively with case
generation mirroring `driver.c` exactly (E5 re-root). It compares bit for bit,
also in place: every red byte against a spread of green, blue and alpha values
for steps -2 to 3, a grid of float colours and 2000 random ones per step.

Quirks it holds: past 255 in any channel all three scale down by the strongest (hue kept, not
white); alpha passes through; a negative step shifts modulo 32 as the platform does.

`--negative-test`: a library that answers nothing (fault 8 in `drive.rs`,
`stub.c` semantics), and 7 faults (faults 1-7 in `drive.rs`, `faults.c`
semantics), must all be caught.

Run: `python3 check.py [--negative-test]`.
