# Attempt 2026-12-22-claude-opus-d9f94f

- Branch: `attempt/2026-12-22-claude-opus-d9f94f`
- Baseline: `1fcee622bdb2`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `41b11425-8a52-4f0a-9c41-f5252a2080fc`
- Agent time: 559s
- Tokens: in 96, cache read 4,048,136, cache write 119,634, out 39,175
- Cost, imputed API-equivalent, not billed (subscription plans): $2.5506 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T17:49:49+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.772% static LOC proxy (ours 26072 + shim 4951 vs legacy 506477 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Quads and polygon fans: camera-facing quads (RB_AddQuadStampExt) and cgame polygons (RB_SurfacePolychain) appended to the draw batch, answered by rust/render, with check

Behavior: Rendering: generated geometry (sprites, autosprite quads, sky quad, cgame polys such as marks and particles) built into the draw batch: corners, fan indexes, packed facing normal and colors

The top legacy costs (huffman, COM_ParseExt, VM_CallInterpreted, Huff_addRef, collision, world visibility, BoxOnPlaneSide, surface batching) are already answered by Rust; the remaining hot entries CL_CgameSystemCalls, RB_StageIteratorGeneric, GLSL_SetUniformVec4, RB_EndSurface, RB_SurfaceVaoCached (VAO cache; r_vaoCache is 0 so it is a GL-bound early return) are GL/host entangled, and R_AddEntitySurface is a large dispatcher. The two remaining CPU geometry writers into the batch with a pure seam are RB_AddQuadStampExt (static weight 715; every sprite, autosprite quad, and the sky quad) and RB_SurfacePolychain (417; every cgame poly: impact marks, particles). Seam is the same free-tail handover the surface-batch slice built (C keeps RB_CheckVao and the overflow flush), so boundary is clean and the native bit-exact check pattern applies. Not in the top-20 list, so the gain is small.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for a player: sprites (explosions, smoke puffs), autosprite faces (flames, flares), the sky box quad and game polygons (impact marks, particles) reach the draw batch with the same bits; smoke map load and seeded playback pass, corpus pictures are the judge. quad-batch check: 60,000 seeded quads and polygons over three seeds, 0 differences in every batch column; 7 faults and a stub caught.

**Which C structures were not carried over, and what replaced them?** The hand-indexed tess.xyz[ndx+k] corner writes, the four repeated VectorCopy4/VectorSet2 blocks and the R_VaoPackNormal/R_VaoPackColor out-parameter calls of RB_AddQuadStampExt, and the per-vertex copy loop plus the index-fan loop with the running tess cursor of RB_SurfacePolychain, are replaced by render::Batch::stamp (a Quad value: corners from a sign table, one packed normal and color filled over the corner column, a constant two-triangle index pattern rebased) and render::Batch::fan (a PolyVertex slice, fan indexes generated as an iterator, columns filled through the same generic Columns helper the surface gather uses, now generic over the vertex type). Rust does not read tess or backEnd: C hands over the free tail (columns the path does not write are null) and the viewer's facing direction explicitly. C keeps RB_CheckVao, the overflow flush and the counters.

**Which quirks were kept, and which test covers each?** Quad corners rounded as (origin +- left) +- up in that order (fault 7); the normal is the reversed view axis packed with round-half-away and zero going to 0, fourth component 0 (fault 3); colors packed c*65535+0.5 truncated (fault 6), with the wasm conversion's saturate-to-32-bit-then-wrap for out-of-range values (not tested: the native check build's C conversion differs out of range, and product inputs are always 0..1); lightmap coordinates repeat the picture ones; tangent and light direction keep stale values for quads; position fourth float never written (fault 1); polygon colors byte*257 (fault 4); polygons of fewer than 3 corners write corners but no indexes (driver queries with 0..3 corners, unit test); index rebase wraps at 16 bits (queries near 65536, fault 5, unit tests). All in harness/checks/quad-batch and rust/render/src/batch.rs tests.

**Which C files left the product build?** No whole file. The corner/copy/fan loops of RB_AddQuadStampExt and RB_SurfacePolychain in tr_surface.c are compiled out of the product behind an early return (IDT3_C_BATCH keeps them as the reference); both symbols still link (they keep the VAO switch, overflow flush and counters), so no retired.toml entry. R_VaoPackNormal/R_VaoPackColor still link (other callers).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 15.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.4 |
| corpus | pass | 0 | 193.2 |
| checks | pass | 0 | 118.4 |
