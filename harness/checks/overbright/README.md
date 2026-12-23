# Overbright colour

Provisional check for how bright stored light is made (`renderergl2/tr_bsp.c`:
`R_ColorShiftLightingBytes` for lightmap and light grid bytes, `R_ColorShiftLightingFloats` for
float colours). Answered by `render::Overbright` through `idt3_rs_overbright_*`
(`binder/src/overbright.rs`); C passes the step (`r_mapOverBrightBits` minus
`tr.overbrightBits`). The product opts in with `IDT3_RUST_OVERBRIGHT`; without it the C stays as the reference.

The seeded demo's lightmaps are loaded before the first sample and only their rendering is
observed, so a wrong shift would show only as a vague brightness change; this check sees it.

`check.py` cuts both functions out of `tr_bsp.c`, builds them twice (C reference, product text
asking Rust) with emcc, and compares bit for bit, also in place: every red byte against a spread
of green, blue and alpha values for steps -2 to 3, a grid of float colours and 2000 random ones
per step.

Quirks it holds: past 255 in any channel all three scale down by the strongest (hue kept, not
white); alpha passes through; a negative step shifts modulo 32 as the platform does.

`--negative-test`: a library that answers nothing, and 7 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
