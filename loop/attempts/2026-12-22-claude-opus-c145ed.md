# Attempt 2026-12-22-claude-opus-c145ed

- Branch: `attempt/2026-12-22-claude-opus-c145ed`
- Baseline: `4c216fb2159b`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `792efb61-632c-40d9-8323-a007f9e926ea`
- Agent time: 509s
- Tokens: in 80, cache read 2,945,381, cache write 94,629, out 32,174
- Cost, imputed API-equivalent, not billed (subscription plans): $1.9899 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T22:31:54+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.409% static LOC proxy (ours 28949 + shim 5762 vs legacy 506872 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Fog holding: which fog volume a sprite, an MD3/MDR/IQM frame or a scene polygon is in, answered by rust/render, with fog-holding check

Behavior: Rendering: fog (which fog volume a drawn thing belongs to)

The top legacy-cost functions (huffman, COM_ParseExt, the VM interpreter, BoxOnPlaneSide, R_AddWorldSurface, marks) are already answered by Rust; CL_CgameSystemCalls and the GL2 stage iterators sit in entangled behaviors without ready seams. The renderer is being built slice by slice; fog vectors, coords and fades are already Rust, but deciding which fog a thing is drawn in is still five copies of the same loop in four C files. Narrow boundary (a point/radius or a corner list plus the fog boxes, returns an int), low validation risk (exact integer comparison), small executed cost (called once per entity/poly per frame).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.02% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Sprites, models, and marks/particles (scene polygons) are fogged by the same fog volume as before; nothing else changes.

**Which C structures were not carried over, and what replaced them?** Five per-format copies of the fog search loop (sprite, MD3, MDR, IQM sphere tests and the poly bounds overlap with AddPointToBounds) were not carried over; render::fog_holding takes one Extent (Ball or Span, with Extent::ball_around for IQM frame boxes and Extent::span_of for polygon corners) and finds the first volume with Iterator::position over the map's fog boxes, read in place from tr.world->fogs.

**Which quirks were kept, and which test covers each?** Kept, covered by harness/checks/fog-holding: a ball merely grazing a volume side is outside while a polygon box touching it is inside (strict vs inclusive comparisons); the first volume in map order wins where volumes overlap; a NaN ball center is held by the first volume (exclusion tests all fail); a NaN polygon corner never widens the box; IQM without bounds uses the default 16-unit box; IQM radius is half the diagonal length rooted like VectorLength; RDF_NOWORLDMODEL, RF_CROSSHAIR and no-world guards stay with the callers.

**Which C files left the product build?** No whole file. The fog search loops in R_SpriteFogNum, R_ComputeFogNum, R_MDRComputeFogNum, R_ComputeIQMFogNum and RE_AddPolyToScene are compiled out on Wasm (IDT3_C_FOGNUM restores them).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 40.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 27.8 |
| artifact-guardrails | pass | 0 | 0.6 |
| corpus | pass | 0 | 218.8 |
| checks | pass | 0 | 186.2 |
