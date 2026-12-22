# Attempt 2026-12-22-claude-sonnet-c645d8

- Branch: `attempt/2026-12-22-claude-sonnet-c645d8`
- Baseline: `0f16422f47cb`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `2ff9e8be-0f30-423c-9c35-1272a920119b`
- Agent time: 198s
- Tokens: in 42, cache read 1,136,521, cache write 61,086, out 14,248
- Cost, imputed API-equivalent, not billed (subscription plans): $0.5006 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T18:58:58+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.934% static LOC proxy (ours 26792 + shim 5167 vs legacy 506570 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Fog coordinates: per-vertex fog s/t (RB_CalcFogTexCoords) answered by rust/render, with check

Behavior: Rendering: fog texture coordinates of a batch from placement, view and fog volume

Top-cost functions (huffman, COM_ParseExt, VM interpreter) are already Rust; the remaining renderer cost is in entangled stage iterators. RB_CalcFogTexCoords is a pure per-vertex function of the fog and placement, directly beside the proven ComputeFogValues seam (render::Fog), so it is a narrow clean slice. Small cost (flare fading only), low risk.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Fog fade of flares (and any user of the fog tex coords) is bit-identical to before.

**Which C structures were not carried over, and what replaced them?** The vec3/vec4 stack temporaries and the per-vertex C loop are bypassed on Wasm; render::Fog::coords (reusing Fog::vectors, optional depth plane) replaces them, so the vector math lives once in Rust instead of twice.

**Which quirks were kept, and which test covers each?** Cut distance computed in double precision then rounded; 1/512 offset added to s; surfaceless fog gives zero depth vector with eye inside; fog index 0 not checked by the caller. Covered by harness/checks/fog-coords (faults 5-8).

**Which C files left the product build?** None as a file; RB_CalcFogTexCoords body stays compiled but bypassed on Wasm (IDT3_C_FOG).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 16.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.6 |
| corpus | pass | 0 | 195.5 |
| checks | pass | 0 | 124.1 |
