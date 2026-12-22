# Attempt 2026-12-22-rescue-2026-12-22-rescue-2026-12-22-resc-claude-sonnet-dac452

- Branch: `attempt/2026-12-22-rescue-2026-12-22-rescue-2026-12-22-resc-claude-sonnet-dac452`
- Baseline: `17c1671f9032`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `a6a9699d-60cf-48b7-bf64-2d7dcda6c8fa`
- Agent time: 203s
- Tokens: in 16, cache read 297,552, cache write 32,013, out 2,725
- Cost, imputed API-equivalent, not billed (subscription plans): $0.1851 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T18:21:02+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.818% static LOC proxy (ours 26302 + shim 4985 vs legacy 506495 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Model mesh batching: MD3 surface (RB_SurfaceMesh frame copy/blend) appended to the draw batch, answered by rust/render, with check (rescue)

Behavior: Rendering: model surface vertices blended between two animation frames, texcoords and rebased indexes written into the draw batch

Rescue of a95de8 re-applied on current main (which now includes the quads slice). Runs per MD3 surface per frame, modest share below RB_SurfaceVertsAndIndexes (0.81%); same proven idt3_batch_tail_t seam; pure function checked bit for bit against C.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.15% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Player, weapon and item MD3 models animate and interpolate exactly as before; rendered frames unchanged.

**Which C structures were not carried over, and what replaced them?** The C pointer-stepping loops over tess (LerpMeshVertexes strides, index and st copy loops) are bypassed on the Wasm path; render::Batch::mesh takes frame slices (optional old frame instead of a backlerp==0 branch) and reuses the shared rebased-index helper.

**Which quirks were kept, and which test covers each?** Blended normals w=0, tangents keep new frame w, shorts truncate toward zero, position w unwritten, lightmap/color/lightdir columns stale, indexes wrap at 16 bits: all covered by harness/checks/mesh-batch with a fault each.

**Which C files left the product build?** None as a file; RB_SurfaceMesh tail and LerpMeshVertexes stay compiled but bypassed on the Wasm path.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 15.9 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.3 |
| corpus | pass | 0 | 195.4 |
| checks | pass | 0 | 190.7 |
