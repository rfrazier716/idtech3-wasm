# Attempt 2026-12-22-claude-sonnet-fb8104

- Branch: `attempt/2026-12-22-claude-sonnet-fb8104`
- Baseline: `01135104c421`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `71c21588-13c5-4ad0-a30e-c54f792d0b75`
- Agent time: 465s
- Tokens: in 42, cache read 1,260,699, cache write 65,297, out 14,603
- Cost, imputed API-equivalent, not billed (subscription plans): $0.5334 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T08:20:49+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.139% static LOC proxy (ours 23283 + shim 4125 vs legacy 505974 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Model culling (R_CullModel, MD3 frame balls then box) answered by rust/render, with oracle

Behavior: Renderer (behavior 8, fix-plan 6.10 follow-up): entity culling of models between two frames, linked now

Entity culling (R_CullBox, R_CullLocalBox, ball tests) just merged but R_CullModel, the combiner that calls them for every visible MD3 entity (players, items), still ran in C; Frustum::model already existed in rust/render but was unlinked and unchecked. Small, clean boundary (planes, pose, two frames in; cull plus deciding test out), so it finishes the 6.10 slice. Executed-instruction gain is small: R_AddEntitySurface is 0.56% and the model combiner is a fraction of it. The big hot entries (huffman, COM_ParseExt, VM) are already retired and CL_CgameSystemCalls is client host 7.2, too large here.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.1% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which MD3 models (players, weapons, items) are drawn or skipped by view culling, and the r_speeds sphere/box counters. Nothing should change on screen.

**Which C structures were not carried over, and what replaced them?** The C switch over CULL_OUT/IN/CLIP with two nested sphere branches and inline min/max box building is replaced by one Frustum::model_staged call returning the answer plus which test decided; the C side only maps that to the r_speeds counters. Not a function-for-function port: ball, box and bounds union live in rust/render's cull module with the earlier slice.

**Which quirks were kept, and which test covers each?** Scaled (nonNormalizedAxes) models skip the ball test; a frame equal to the old frame asks one ball; two balls that agree on clip fall through to the box and bump the sphere-clip counter; r_nocull gives Clip; ClearBounds' 99999 start. All covered by model-culling (bit-exact answers and counters, faults 1-8).

**Which C files left the product build?** None leave the build: R_CullModel keeps its name and a thin C wrapper; the C body stays under IDT3_C_CULL as the oracle reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 25.7 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 55.2 |
| corpus | pass | 0 | 517.9 |
| oracles | pass | 0 | 659.1 |
