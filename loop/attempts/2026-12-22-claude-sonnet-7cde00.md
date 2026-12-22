# Attempt 2026-12-22-claude-sonnet-7cde00

- Branch: `attempt/2026-12-22-claude-sonnet-7cde00`
- Baseline: `a8cda6d2948b`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `0dde1570-1f16-40d0-a7cc-1d99ed1ea55b`
- Agent time: 176s
- Tokens: in 32, cache read 835,738, cache write 61,169, out 14,079
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4691 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T18:49:42+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.921% static LOC proxy (ours 26760 + shim 5123 vs legacy 506557 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Fog vectors: per-surface fog distance/depth vectors and eye depth (ComputeFogValues) answered by rust/render, with check

Behavior: Rendering: fog parameters of a surface computed from its placement, the view and the fog volume

Top-cost functions (huffman, COM_ParseExt, VM interpreter) are already answered by Rust; the remaining renderer cost sits in entangled stage iterators. ComputeFogValues runs per stage of every fogged surface, is a pure function of placement and fog volume, and fits the proven binder seam style, so it is a clean narrow slice below RB_IterateStagesGeneric.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.02% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Fog on fogged surfaces (water, fog volumes) renders exactly as before; the shader gets the same vectors bit for bit.

**Which C structures were not carried over, and what replaced them?** The C stack of vec3/vec4 temporaries and VectorScale4 are bypassed on the Wasm path; render::Fog/FogSpot/FogVectors (optional depth and plane instead of a hasSurface flag with a half-written output) replace them.

**Which quirks were kept, and which test covers each?** Depth vector left untouched for a fog without surface, eye depth 1 there, summation order kept for bit-equal rounding: covered by harness/checks/fog-vectors (sentinel destination, faults 7 and 8).

**Which C files left the product build?** None as a file; the body of ComputeFogValues stays compiled but bypassed on the Wasm path (IDT3_C_FOG).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 16.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.7 |
| corpus | pass | 0 | 195.2 |
| checks | pass | 0 | 123.5 |
