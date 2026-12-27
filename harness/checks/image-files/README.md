# Picture files: Rust against tr_image_*.c and puff.c

Fix-plan 6.5. Decodes PNG, TGA, PCX, and BMP picture files to 32-bit RGBA
(`R_LoadPNG`, `R_LoadTGA`, `R_LoadPCX`, `R_LoadBMP`) in `rust/formats`
(`formats::image::Picture`). JPEG and PVR have their own checks.

Builds the C reference from `driver.c` (plus `q_shared.c` and
`q_math.c`) with the C readers (`tr_image_png.c`, `tr_image_tga.c`,
`tr_image_pcx.c`, `tr_image_bmp.c`, and `puff.c`) as Wasm for node, and
the Rust arm as a native binary from `drive.rs`, calling
`formats::image::Picture` directly and mirroring the reporting of
`tr_image_rust.c` and the lines of `driver.c` (E5 re-root; no binder).
Both load the same pack pictures, generated whole
and damaged files, and missing-file probes. For each file they print one line
with every engine message (`ri.Printf`), any `ERR_DROP` error text, the
decoded size and a 64-bit FNV-1a hash of the RGBA pixels (or `no picture`),
and any leaked allocations on a successful load. The lines must be equal.
There is no tolerance.

```sh
.venv/bin/python harness/checks/image-files/check.py --negative-test
```

`--all-packs` also checks the pictures of every `.pk3` in the build, not only
`harness.pk3`. `--seed` (default `1`) and `--rounds` (default `20`) control
the generated corpus in `corpus.py`. `expected.txt` and `got.txt` in `--out`
(default `harness/out/image-files`) hold all lines; nothing from the packs or
corpus is committed. The run also requires at least one pack picture and both
decoded and refused files for every format (`png`, `tga`, `pcx`, `bmp`).

| | What |
|---|---|
| Packs | Every PNG, TGA, PCX, and BMP in `harness.pk3` (or all packs with `--all-packs`) |
| PNG | All color types (0, 2, 3, 4, 6) and valid depths (1, 2, 4, 8, 16), plain and Adam7 interlaced, all 5 filter types, varied zlib levels/strategies and split `IDAT` chunks, `tEXt`, `PLTE`, `tRNS` before or behind `IDAT`, plus edge/malformed cases: extra or short inflated data, invalid filter byte, wrong `tRNS` length, empty `tEXt`/`tRNS`/`IDAT` chunk, non-`IDAT` chunk between `IDAT`s, missing `IEND` |
| TGA | Type 2 (uncompressed RGB 24/32-bit), type 3 (uncompressed 8/24/32-bit), type 10 (RLE RGB 24/32-bit), image-ID comments, attribute flags including top-down (`0x20`/`0x28`), optional 26-byte footer, and unsupported types/depths (`(3, 16)`, `(3, 4)`, `(1, 8)`, `(2, 16)`, `(10, 16)`, `(11, 8)`) |
| BMP | 8-bit paletted, 24-bit, 32-bit, unsupported depths (1, 4, 48), positive and negative heights, `BM`/`BX`/`XM` signatures, and header-to-pixel gaps |
| PCX | RLE 8-bit paletted images with or without a gap before the `0x0c` palette marker, plus boundary sizes around the 1024 limit and 16-bit `xmax+1`/`ymax+1` wraparound (`1023x2`, `1024x2`, `2x1023`, `2x1024`, `65536x3`, `3x65536`) |
| Damaged and missing | 6 mutated copies of every generated file (truncation anywhere, truncation inside header, 1, 2, or 5 byte flips/overwrites in header or body) plus `missing.png`, `missing.tga`, `missing.pcx`, `missing.bmp` |

## Negative test

`--negative-test` runs against the generated and missing files (`made.txt`) to
show that the comparison has teeth:

- A do-nothing library (fault 22 in `drive.rs`, `stub.c` semantics: open
  zeroes `found` and returns 0; decode returns 0 without writing pixels)
  has to be noticed, against a fresh C run on the same generated files.
- Faults 1-21 in `drive.rs` (`faults.c` semantics at the open/decode
  boundary) spoil one thing at a time. Each has to be caught:
  - **Refusing supported variants (1–2):** refusing RLE TGA (type 10) as
    `IDT3_VARIANT` (1); refusing interlaced PNG as `IDT3_DAMAGED` (2).
  - **Top-down TGA warning flag (3–4):** clearing `found->top_down` (3);
    setting `found->top_down` true on every accepted picture (4).
  - **Error detail and refusal codes (5–8, 10–11):** zeroing `found->detail`
    (5); collapsing any `open` refusal to `IDT3_DAMAGED` (6); turning
    `IDT3_NO_HEADER` into `IDT3_CUT` (7); turning PNG `IDT3_SIZE` into
    `IDT3_DAMAGED` so the invalid-size warning is lost (8); turning a `decode`
    refusal into success (10); collapsing any `decode` refusal to
    `IDT3_DAMAGED` (11).
  - **Dimensions (9):** swapping `found->width` and `found->height` (9).
  - **Channel order and transparency (12–16):** swapping red and blue (12);
    forcing alpha to 255 on grayscale PNG (13), RGB PNG (14), indexed PNG
    (15), and TGA (16).
  - **Single-bit pixel accuracy (17–20):** flipping the lowest bit of red on
    16-bit PNG (17), green on BMP (18), blue on PCX (19), and red on the last
    pixel of any decoded picture (20).
  - **Orientation quirk (21):** vertically flipping top-down TGA rows
    (`attributes & 0x20`), which C ignores (21).

## Where Rust differs on purpose

The corpus and driver avoid or contain these because the C readers have
memory-safety bugs on them:

- **16-bit BMP (`corpus.py` omits depth 16 and rewrites damaged depth 16 to
  24):** `tr_image_bmp.c` reads `shortPixel` from the uninitialized output
  pointer `pixbuf` instead of the file buffer `buf_p` and advances `pixbuf` by
  6 bytes per pixel instead of 4, overflowing the output allocation.
  `formats::image::bmp` reads 16-bit 5-5-5 pixels from the file data and
  writes 4 RGBA bytes per pixel.
- **Truncated PCX:** after printing `"PCX file truncated"`, `tr_image_pcx.c`
  frees the file and scratch buffers without returning, continuing to read
  freed memory and freeing both buffers a second time. Rust stops cleanly and
  frees once. `driver.c` stops recording prints and skips `free` once
  `"PCX file truncated"` is seen so both compare equally up to the bug.
- **Refused PCX file leak:** `tr_image_pcx.c` returns without calling
  `ri.FS_FreeFile` on `"Bad or unsupported pcx file"`. the Rust arm
  always frees the file buffer. `driver.c` reports leaked blocks only when a
  picture was returned.
- **PCX shorter than 769 bytes:** `tr_image_pcx.c` checks `end[-769]` without
  confirming the file is at least 769 bytes long, reading before the start of
  the allocation. Rust uses `last_chunk::<769>()`. `driver.c` pads every
  allocated block with a 4,096-byte `MARGIN` (zeroed for files) so C reads
  zero and also reports `"PCX missing palette"`.
- **Oversized PNG `PLTE` and short `IDAT` payloads:** `tr_image_png.c` writes
  `PLTE` entries into a fixed 256-entry stack array without an upper bound
  check and subtracts 6 from unsigned `CompressedDataLength` before calling
  `puff()`. Rust rejects `PLTE` over 768 bytes and `IDAT` payloads shorter
  than 6 bytes, and caps the inflated size at 1032x the compressed bytes
  before allocating.
- **TGA allocation order:** `tr_image_tga.c` allocates `targa_rgba` before
  checking `id_length` and truncation; the Rust arm validates header and
  minimum length in `open` before `ri.Malloc` and frees `rgba` if `decode`
  fails.
