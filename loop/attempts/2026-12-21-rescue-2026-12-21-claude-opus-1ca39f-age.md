# Attempt 2026-12-21-rescue-2026-12-21-claude-opus-1ca39f-age

- Branch: `attempt/2026-12-21-rescue-2026-12-21-claude-opus-1ca39f-age`
- Baseline: `7144a759bcd9`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `72e8baa8-b1dc-4661-906a-a1d3a5112c23`
- Agent time: 683s
- Tokens: in 74, cache read 2,860,713, cache write 101,964, out 36,315
- Cost, imputed API-equivalent, not billed (subscription plans): $2.1145 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-21T09:16:54+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 3.847% static LOC proxy (ours 17130 + shim 3091 vs legacy 505342 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Picture files: PVR textures in rust/formats (tr_image_pvr.c leaves the product)

Behavior: Renderer asset decoding (behavior 8, fix-plan 6.5 follow-up): PVR picture files decoded to RGBA

The prior attempt (1ca39f) died at launch with no task, no output and no commits, so this rescue picks fresh. Cost: the hot legacy entries are either already retired (huffman, VM_CallInterpreted, COM_ParseExt's script search) or sit behind seams that are not ready (CL_CgameSystemCalls = client host 7.2, R_AddWorldSurface and the draw path = renderer cutover, unlinked). The only slices finishable in one 30-minute session are narrow load-time readers. PVR is the last C picture reader besides libjpeg: text-free bytes in, RGBA out, no GL state, and it reuses the 6.5 seam (idt3_rs_image_open/decode) with one more format, so validation risk is low and the boundary is the cleanest available. JPEG is larger and must match libjpeg's IDCT bit for bit, too much for this session.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing on the seeded demo (no PVR files in the packs). A player or modder loading a Dreamcast PVR texture gets the same pixels, the same silent failures, and the same ERR_DROP messages as before; the only intended difference is that bytes outside a damaged file read as zero instead of whatever memory follows.

**Which C structures were not carried over, and what replaced them?** pvr_t/gbix_t header overlays written in place, the pvr_pixel_func_t/pvr_image_func_t function-pointer dispatch, the mm_offset/mm_offset_vq/log2approx lookup tables, and the in-place LittleLong fix-ups were not carried over. Replaced by bounds-safe byte readers over an immutable slice, a Color enum and an Order enum (Rows/Twiddled/Blocks) chosen once at open, closed-form sizes for the skipped mipmap levels, and a Morton-interleave twiddle on the square part. It plugs into the existing Picture::open/decode seam (one format and two refusal codes added) instead of a new FFI pair.

**Which quirks were kept, and which test covers each?** 1555 shift-by-4 top-bit loss, 4444 alpha always 15, block pictures twiddled with whole-picture size, unwritten pixels left as the caller's memory (odd last row/column, sides < 2), C's -1 marker reused as an offset (one-color picture for twiddled mipmapped with an untwiddleable height; silent no-picture otherwise), refusals only when a pixel is visited, zero-sized pictures returned, negative GBIX skips. All covered by harness/oracles/image-pvr (3,001 generated files, 0 differences, 11 faults incl. one that overwrites unwritten pixels).

**Which C files left the product build?** engine/code/renderercommon/tr_image_pvr.c (removed from engine/cmake/renderer_common.cmake; listed in binder/retired.toml). Source stays as the oracle reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.0 |
| check-no-assets | pass | 0 | 0.6 |
| build | pass | 0 | 30.3 |
| smoke | pass | 0 | 10.3 |
| seeded-compare | pass | 0 | 75.5 |
| reference-compare | pass | 0 | 37.3 |
| oracles | pass | 0 | 2161.8 |
| measure-progress | fail | 1 | 37.3 |
