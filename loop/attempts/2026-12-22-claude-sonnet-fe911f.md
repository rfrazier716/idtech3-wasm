# Attempt 2026-12-22-claude-sonnet-fe911f

- Branch: `attempt/2026-12-22-claude-sonnet-fe911f`
- Baseline: `31651b806525`
- Agent: claude-sonnet (exit None)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-22T21:13:31+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.217% static LOC proxy (ours 28151 + shim 5441 vs legacy 506715 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Sky cloud coordinates: the cloud layer's picture coordinate at each sky box grid position (R_InitSkyTexCoords) answered by rust/render, with sky-cloud-coords check

Behavior: Rendering: sky box and cloud layers, cloud coordinate table per sky material

Last piece of the sky family: MakeSkyVec, RB_ClipSkyPolygons and FillCloudBox are already Rust; R_InitSkyTexCoords still builds s_cloudTexCoords in C (6*81 points with sqrt, acos and normalise) at every sky shader parse. Cost is small (once per sky shader, not per frame; top-cost legacy functions are already answered or entangled with the cgame/syscall seam), complexity low, boundary clean: one float in, 972 floats out. The unused s_cloudTexP table is dropped. Bit-exact check against the real C function.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Sky materials with clouds draw the cloud layer with the same picture coordinates at every sky box grid position, bit for bit; nothing else changes.

**Which C structures were not carried over, and what replaced them?** The s_cloudTexP table (kept per grid position, never read) and the nested loops over the C arrays were not carried over. render::cloud_coords builds the whole CloudCoords table from the sky point and a height, with the platform sqrt/acos passed in as closures.

**Which quirks were kept, and which test covers each?** Kept, covered by harness/checks/sky-cloud-coords (bit for bit against the real C function): single-precision steps with root and quotient in double; Q_acos clamp; zero length not normalised; zFar pinned to 1024 for the table; height 0 and random heights.

**Which C files left the product build?** No whole file. The R_InitSkyTexCoords body in tr_sky.c is compiled out on Wasm (IDT3_C_BATCH restores it).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 18.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 14.6 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 198.5 |
| checks | pass | 0 | 140.8 |
