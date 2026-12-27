# Picture shrinking

Provisional check for the sizes pictures get before upload (`renderergl2/tr_image.c`):
stretching a picture to new sides (`ResampleTexture`, used by `RawImage_ScaleToPower2` to make
mipmapped pictures power-of-two) and halving it (`R_MipMapsRGB` for colour,
`R_MipMapNormalHeight` for normal maps, plain and swizzled), used for `r_picmip`, the texture
size limit and mip levels made on the CPU. Answered by `render::stretch` and `render::Halver`,
driven natively through `drive.rs` (the halver built with the platform `powf`, as the C
side calls it). The C stays as the reference under `IDT3_C_SHRINK`.

The seeded demo loads few non-power-of-two pictures and runs with WebGL's own mipmap generation,
so most of this is invisible to the corpus; this check is what sees it.

`check.py` cuts the three C functions out of `tr_image.c`, builds that arm with emcc,
builds `drive.rs` as a native binary calling the crate directly, and compares the lines
both print, every byte of the buffer in base64 bit for bit: halving over 14 x
14 sizes from 1 to 64 (odd, thin and single-pixel included) with 7 pixel patterns, stretching
between those sizes and their power-of-two, lower power-of-two and half sizes, then 2000 random
sizes up to 72. Case generation in `drive.rs` mirrors `driver.c` exactly.

Quirks it holds: an odd last row/column is dropped and, with an odd width, each row pair starts
one pixel further back; a one-pixel-thin colour picture averages neighbouring pairs of the line
while a thin normal map is left as it is; colour averages in light (2.2 curve through `powf`),
alpha as plain bytes; normal maps renormalise with the one-step fast inverse square root and keep
the highest height; stretching samples at a quarter and three quarters with 16.16 columns and
double rows.

`--negative-test`: a library that answers nothing (fault 8, the `stub.c` semantics in
`drive.rs`), and 7 faults (the `faults.c` semantics in `drive.rs`), must all be caught.

Run: `python3 check.py [--negative-test]`.
