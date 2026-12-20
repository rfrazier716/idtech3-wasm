# Attempt 2026-12-20-phase-6-5-rescue-finish-picture-file-doc

- Branch: `attempt/2026-12-20-phase-6-5-rescue-finish-picture-file-doc`
- Baseline: `a7f72c19e355`
- Agent: neon-xhigh (exit 0)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Session: `dea08ca5-96d1-4a5e-bfde-8da992c312e5`
- Agent time: 627s
- Tokens: in 0, cache read 3,481,784, cache write ?, out 50,829
- Cost, imputed API-equivalent, not billed (subscription plans): $1.2847 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-20T15:28:38+00:00

Progress (ours vs legacy C): 79.216% legacy execution eliminated vs fixed baseline (ours share 59.279%, perf ratio 0.5104); 3.024% static LOC proxy (ours 12655 + shim 3073 vs legacy 504397 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 6.5 rescue: picture-file oracle docs and Phase 6.2-6.5 status sweep

Behavior: 8. Renderer, picture file decoding (PNG/TGA/PCX/BMP in rust/formats, substitution order #6) - documentation and status rescue

The previous attempt (2026-12-20-claude-opus-5ca6de, merged at a7f72c1) landed Phase 6.5 picture files with a passing gate, but hit a model limit before writing harness/oracles/image-files/README.md, updating status/plan docs, or recording task.json review answers. Main CI is red because tools/check-rust-guardrails.py source fails on the missing negative-test documentation in harness/oracles/image-files/README.md. This docs-only rescue eliminates 0.0% legacy execution, carries zero behavior risk, restores green source guardrails, sweeps Phase 6.2-6.5 doc debt across README.md, AGENTS.md, docs/fix-plan.md, and rust/DEPENDENCIES.md, and supplies the missing review answers for Phase 6.5.

Oracle for paths the seeded demo does not exercise: Docs-only rescue (no behavior change). Documents and verifies harness/oracles/image-files (Rust formats::image against tr_image_png.c, tr_image_tga.c, tr_image_pcx.c, tr_image_bmp.c, and puff.c on pack pictures plus generated whole and damaged files; exact output match, do-nothing stub, and 21 faults); checked with python3 tools/check-rust-guardrails.py source and ./tools/check-no-assets.sh.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 79.216 (error +79.216 pts)

## Review questions

**What can a player, guest, or peer observe?** This rescue changes only documentation (no runtime behavior change). For the Phase 6.5 picture-file slice it rescues (merged at a7f72c1): players and guests observe the same decoded RGBA textures, dimensions, warnings (top-down TGA, invalid PNG size), and ERR_DROP error messages for PNG, TGA, PCX, and BMP files as C. Observable safety improvements over C on malformed inputs: 16-bit BMP reads from input file bytes instead of uninitialized output memory and overflowing the buffer; truncated PCX stops cleanly after printing 'PCX file truncated' instead of continuing on freed memory and double-freeing; refused PCX frees its file buffer instead of leaking it; PCX shorter than 769 bytes avoids reading before the buffer; PNG bounds PLTE to 256 entries and refuses IDAT payloads shorter than 6 bytes.

**Which C structures were not carried over, and what replaced them?** This rescue replaces no C itself (documentation only). For the Phase 6.5 slice being rescued (a7f72c1): C's format-specific header and decoder structs (struct BufferedFile, struct PNG_ChunkHeader, struct PNG_Chunk_IHDR, uint8_t OutPal[1024], TargaHeader, pcx_t, BMPHeader_t, and puff's struct state / struct huffman) were not carried over. They were replaced in rust/formats/src/image.rs and image/{png,tga,pcx,bmp}.rs by a unified Picture<'a> holding dimensions, top_down flag, and a borrowing Pixels<'a> enum (Png, Tga, Pcx, Bmp) that validates headers and computes size in Picture::open before decoding into a caller-owned RGBA slice in Picture::decode, a typed Refusal enum instead of inline ri.Error/ri.Printf calls, Chunks<'a>/Palette<'a> slice cursors for PNG, Fields<'a> for TGA/PCX/BMP headers, a shared upwards<N>() bottom-up row helper, and single-pass miniz_oxide inflate instead of two-pass puff.c. Across the binder boundary, binder/src/image.rs exposes a 16-byte Found struct and two stateless functions (idt3_rs_image_open, idt3_rs_image_decode).

**Which quirks were kept, and which test covers each?** This rescue adds no quirks (documentation only). For the Phase 6.5 slice being rescued (all covered byte-for-byte against C by harness/oracles/image-files/check.py --negative-test): PNG ignores chunk CRCs and zlib Adler-32, keeps only the upper 8 bits of 16-bit samples while matching tRNS against full 16-bit values (or lower bytes for <=8-bit), treats an empty chunk as having no checksum so subsequent chunks are unread, collects only the first contiguous IDAT run requiring a following chunk header, and accepts tRNS behind IDAT; TGA ignores the top-down attribute bit (0x20) while printing a warning, carries RLE runs across row boundaries dropping overflow past the top row, and preserves C's error precedence; PCX wraps xmax+1/ymax+1 in 16 bits (allowing 0-area on 0xffff), rejects sides >=1024, ignores bytes_per_line, and lets pixels run into the palette; BMP accepts either 'B' at byte 0 or 'M' at byte 1, decodes negative heights bottom-up, and reads unpadded rows.

**Which C files left the product build?** This rescue retires no additional C files (documentation only). The Phase 6.5 slice it rescues (merged at a7f72c1, listed in binder/retired.toml) retired five whole C files from engine/cmake/renderer_common.cmake: engine/code/renderercommon/tr_image_png.c, engine/code/renderercommon/tr_image_tga.c, engine/code/renderercommon/tr_image_pcx.c, engine/code/renderercommon/tr_image_bmp.c, and engine/code/renderercommon/puff.c. JPEG (tr_image_jpg.c) and PVR (tr_image_pvr.c) remain in C.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.7 |
| build | pass | 0 | 32.3 |
| smoke | pass | 0 | 14.1 |
| seeded-compare | pass | 0 | 72.3 |
| reference-compare | pass | 0 | 37.6 |
| oracles | pass | 0 | 1122.9 |
| measure-progress | pass | 0 | 103.8 |
