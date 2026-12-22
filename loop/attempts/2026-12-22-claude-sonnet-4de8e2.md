# Attempt 2026-12-22-claude-sonnet-4de8e2

- Branch: `attempt/2026-12-22-claude-sonnet-4de8e2`
- Baseline: `471a07800c0d`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `5f8f1ed3-faae-4dd5-b135-215be96ea93d`
- Agent time: 349s
- Tokens: in 32, cache read 878,678, cache write 59,366, out 11,299
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4384 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T20:08:55+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.138% static LOC proxy (ours 27772 + shim 5361 vs legacy 506680 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Sky box points: the point on each sky box side and its picture coordinate (MakeSkyVec) answered by rust/render, with check

Behavior: Rendering: sky box and cloud layers, placing grid points on the six cube sides

Top-cost items (huffman, COM_ParseExt, VM) are already Rust; the rest of the hot list is GL plumbing tied to the renderer cutover. MakeSkyVec is the next pure piece of sky drawing after the reach (RB_ClipSkyPolygons): called per grid point of every sky side and cloud layer each frame, a clean value-in value-out seam, bit-exact checkable natively.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Sky boxes and cloud layers sit at the same points with the same picture coordinates as before, bit for bit; nothing else changes.

**Which C structures were not carried over, and what replaced them?** The st_to_vec table walked by signed index with a local b[] array and in-place clamping of the parameters are not carried over; render::SkyPoint is a value built from the side, grid position, far plane and seam edge, and C copies out its point and coordinate.

**Which quirks were kept, and which test covers each?** Kept: box size is zFar/1.75 computed in double then rounded to float; (s+1)*0.5 and 1-t in double; coordinates clamped to the seam edge (0..1 for the box, 1/256..255/256 for clouds); out-of-range grid values extrapolate; a null st output is allowed. All covered by harness/checks/sky-point (bit comparison, 5 faults, stub).

**Which C files left the product build?** None as a file; the C body of MakeSkyVec in tr_sky.c stays compiled but bypassed on Wasm (IDT3_C_BATCH restores it) until the renderer cutover.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 23.6 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 21.2 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 213.9 |
| checks | pass | 0 | 165.7 |
