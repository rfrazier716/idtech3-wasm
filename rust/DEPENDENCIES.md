# Third-party crates

Every third-party package in a `Cargo.lock` of this repository, direct or
transitive, has a row here with its exact version.
`tools/check-rust-guardrails.py source` compares the two in both
directions, and rejects a row with an empty cell. Whether a cell is true is
for the review of the commit that adds it.

| Crate | Version | Why it is hard to write | Wasm without JS | Measured size | Transitive dependencies | License |
|---|---|---|---|---|---|---|
| `miniz_oxide` | `0.9.1` | Hardened DEFLATE inflate for `.pk3` zip entries (`rust/vfs`) and PNG `IDAT` streams (`rust/formats`) | `no_std`; builds for `wasm32-unknown-unknown`, 0 new host imports | +18,008 bytes on `dist/ioquake3.wasm` (`2,349,475` -> `2,367,483` with `rust/vfs` replacing `unzip.c`/`ioapi.c`/zlib in Phase 5.1); already in the product when `rust/formats` added PNG inflate in Phase 6.5 (replaces `puff.c`, no new crate or transitive dependency) | `adler2` 2.0.1 | MIT OR Zlib OR Apache-2.0 |
| `jpeg-encoder` | `0.7.1` | Baseline JPEG encode for screenshots and AVI motion frames (`rust/formats`); DCT, quantization, and Huffman done correctly across odd dimensions and subsampling factors | `no_std` plus alloc without default features; builds for `wasm32-unknown-unknown`, 0 new host imports | +61,512 bytes spike delta 2026-12-25 (scratch cdylib, fat LTO); product net measured at wiring when jpeg-9f encoder subset and `tr_image_jpg.c` leave in the same diff | none | (MIT OR Apache-2.0) AND IJG |
| `adler2` | `2.0.1` | Adler-32 checksum required by `miniz_oxide` | `no_std`; builds for `wasm32-unknown-unknown`, 0 new host imports | Included in `miniz_oxide` measurement above | none | 0BSD OR MIT OR Apache-2.0 |

## Accepting a crate

All of these, from [fix-plan 3.6](../docs/fix-plan.md):

- **Hard to write correctly, not merely tedious.** A correctly rounded
  `pow` or a hardened inflate is hard. A bit reader, a small vector or an
  error enum is tedious: write it.
- **Works on `wasm32-unknown-unknown` without generated JS.** It builds for
  that target and adds nothing to `wasm-imports.txt`. A `no_std` system can
  only use a `no_std` crate.
- **Measured size.** Bytes of `dist/ioquake3.wasm` with the crate and the
  code that uses it, minus the same build without them. Use only the
  features needed. The size budget in `guardrails.toml` still applies.
- **Transitive dependencies** are named in the row, and each has its own.
- **Dependency audit in the PR (Ryan, 2026-12-25).** Every PR that
  brings in or relies on a third-party library states: (1) what
  percentage of the library we actually utilize, measured honestly
  with the denominator named (public API surface used versus exposed,
  and/or linked code retained versus crate size); (2) why reuse is
  needed rather than rolling our own; (3) usage and maturity evidence
  (crates.io downloads, age, version); (4) measured size.
- **GPL-compatible license.** The engine is GPL version 2 or later. MIT,
  BSD, Zlib and similar are fine. Apache-2.0 alone is not compatible with
  version 2; a crate that also offers MIT is.

The crate arrives in the commit of the slice that uses it, together with
its row. After changing dependencies of a crate the binder uses, update
`binder/Cargo.lock` too.

## Dependency audit: jpeg-encoder 0.7.1

Ryan approved 2026-12-25. Audit per the standing rule above.

- **Utilization.** We call 3 of the 23 public `Encoder` methods
  (`new`, `set_sampling_factor`, `encode`), 13 percent by method
  count, and 3 of 11 re-exported public types (`Encoder`,
  `ColorType`, `SamplingFactor`), 27 percent by type count. One
  `ColorType` variant (`Rgb`) and two `SamplingFactor` variants
  (`F_1_1`, `F_2_2`) are used. The unused surface is progressive
  scans, restart intervals, optimized Huffman tables, custom
  quantization, density, and APP/ICC/EXIF metadata. By linked code
  the retained fraction is much higher: the baseline encode path
  (DCT, quantization, Huffman, markers, color conversion) is the
  bulk of the 4,041-line crate, and the spike delta below is that
  path with the unused features dead-code eliminated.
- **Why reuse.** Baseline JPEG encode is feasible to write
  (800 to 1,200 lines) but correctness across odd dimensions,
  subsampling factors, and quality extremes is exactly the long
  tail a battle-tested encoder already covers, at zero transitive
  dependencies and no generated JS. Ryan approved reuse over
  rolling our own on 2026-12-25.
- **Usage and maturity.** 14.3 million crates.io downloads all
  time, 6.47 million in the 90 days before 2026-12-25, first
  published April 2021, 13 versions, current 0.7.1. Pre-1.0 in
  number only; the JPEG format underneath is frozen.
- **Measured size.** +61,512 bytes spike delta 2026-12-25
  (scratch cdylib for `wasm32-unknown-unknown`, fat LTO, baseline
  482 bytes). Product net is measured at the wiring slice when
  the jpeg-9f encoder subset and `tr_image_jpg.c` leave in the
  same diff.

## Candidates

None of the remaining candidates is approved yet. Each still needs its
measurements and its row (`miniz_oxide` moved to the approved table above in
Phase 5.1, and is also reused by `rust/formats` for PNG inflate in Phase 6.5).

- Likely accepted: `libm` (float functions in `no_std`) and `itertools` if it
  turns out useful.
- Decided by measurement, when their slice comes: decoders for JPEG (PNG, TGA,
  PCX, and BMP are decoded in `rust/formats` using `miniz_oxide`) and for
  Vorbis / Opus.

## Not in the product

`guardrails.toml` lists these under `banned`. They are rejected in any
`Cargo.lock`, also as a dependency of another crate and also with a row
above. The list names known crates; one it does not know still needs a row.

| Crates | Reason |
|---|---|
| wgpu, winit | Large layers over the few browser calls `host-web` makes |
| wasm-bindgen, web-sys, js-sys | Generate JS |
| tokio | The engine is stepped by its host; there is nothing to schedule |
| image | Many formats, of which the game needs a few |
| bevy and other ECS crates, slotmap, generational arenas | See "Storage" in [README.md](README.md) |
