# Picture brightness

Provisional check for how bright pictures come out (`renderergl2/tr_image.c`): the `r_gamma`
and `r_intensity` curves built by `R_SetColorMappings`, the hardware gamma ramp it hands to
`GLimp_SetGamma`, the colour of a texture before upload (`R_LightScaleTexture`, from `Upload32`)
and the gamma of a screenshot (`R_GammaCorrect`). Answered by `render::Brightness` through
`idt3_rs_brightness_*` (`binder/src/brightness.rs`). The C tables stay as the reference under
`IDT3_C_BRIGHTNESS`.

The seeded demo runs with `r_gamma 1` and `r_intensity 1`, where every curve is the identity, so a
library that does nothing passes the corpus; this check is what sees the curves.

`check.py` cuts the tables and the three functions out of `tr_image.c`, builds them twice (C
reference, product text asking Rust) with emcc, and compares bit for bit, for 280 fixed settings
(gamma -1 to 9, intensity -2 to 300, so the cvar clamps are crossed) and 2000 random ones: the
hardware ramp, RGBA pixels in all four cases (mipmapped or not, display gamma or not) and
screenshot bytes.

`--negative-test`: a library that answers nothing, and 9 faults through `ld --wrap`
(`faults.c`), must all be caught.

Run: `python3 check.py [--negative-test]`.
