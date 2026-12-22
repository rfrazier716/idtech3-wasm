# Attempt 2026-12-22-claude-opus-da87f3

- Branch: `attempt/2026-12-22-claude-opus-da87f3`
- Baseline: `92ee963f9838`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `7f5536bf-4062-407c-8837-c79f06c55b65`
- Agent time: 323s
- Tokens: in 68, cache read 2,312,088, cache write 91,955, out 26,839
- Cost, imputed API-equivalent, not billed (subscription plans): $1.7351 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T21:25:27+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.265% static LOC proxy (ours 28375 + shim 5496 vs legacy 506746 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Shader text deforms: the glyph quads a deformVertexes text0-7 surface becomes (DeformText) answered by rust/render, with text-deform check

Behavior: Rendering: material vertex deforms (deformVertexes text0..text7: a quad replaced by a row of character-sheet glyphs spelling refdef text)

The hot legacy functions are already answered (huffman, COM_ParseExt, VM interpreter, BoxOnPlaneSide) or sit behind seams that are not ready (CL_CgameSystemCalls needs the client host, Phase 7; RB_StageIteratorGeneric/GLSL uniforms belong to the renderer cutover). DeformText is the last CPU deform in tr_shade_calc.c still computed in C (wave, bulge, move, normals, autosprite, autosprite2 are Rust). Cost is negligible (no stock map in the seeded demo uses text deforms), complexity is low and the boundary is clean: four corners, a normal and a byte string in, a list of glyph quads out; the batch stamp seam already exists. Validation risk is low because a native bit-exact check against the real C function covers it.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A sign whose material says deformVertexes text0..text7 shows the scene text as the same row of character-sheet glyphs, bit for bit (positions, half extents, sheet cells, white color). No map in the gate's pack uses it; the seeded demo and every other picture are unchanged.

**Which C structures were not carried over, and what replaced them?** The C pass over the shared tess arrays (origin/width/height scratch vectors mutated in place, clearing counters mid-layout, calling the stamp per character inside the layout loop) was not carried over. render::Lettering is computed once from the four corners and the normal (first place, half width, half height) and yields Glyph values as an iterator over the text bytes; C only unpacks the normal and stamps what it gets back through the existing batch seam.

**Which quirks were kept, and which test covers each?** Kept, covered by harness/checks/text-deform (bit for bit against the real DeformText): places stepped from the last one so rounding accumulates along the row (fault 1); spaces take a place but draw nothing (fault 2); sheet cell from the unsigned byte, high bytes in the lower half (fault 6); half height and 0.75 width ratio (fault 4); width from normal x down, row laid out from the end (fault 5); strict min/max of corner heights from 999999/-999999; an empty text still moves the start back one place; only the first four corners count.

**Which C files left the product build?** No whole file. The DeformText layout in tr_shade_calc.c is compiled out on Wasm behind an early return (IDT3_C_LETTERING restores it); the source stays as the reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 17.6 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 20.7 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 199.1 |
| checks | pass | 0 | 151.3 |
