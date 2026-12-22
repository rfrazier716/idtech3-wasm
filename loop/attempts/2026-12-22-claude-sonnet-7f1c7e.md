# Attempt 2026-12-22-claude-sonnet-7f1c7e

- Branch: `attempt/2026-12-22-claude-sonnet-7f1c7e`
- Baseline: `84a6207b2f59`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `be8006a0-aabc-4c5e-a56f-59c6fbab94a5`
- Agent time: 313s
- Tokens: in 58, cache read 1,671,709, cache write 69,262, out 18,175
- Cost, imputed API-equivalent, not billed (subscription plans): $0.6261 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T07:10:52+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.027% static LOC proxy (ours 23253 + shim 3524 vs legacy 505879 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Noise field (R_NoiseInit / R_NoiseGet4f) in rust/render, with oracle; not yet linked

Behavior: Renderer (behavior 8): vertex deform noise and glow noise, tr_noise.c; unlinked until wired

The hot legacy entries (huffman, COM_ParseExt script search, VM_CallInterpreted) are already retired. CL_CgameSystemCalls is client host 7.2; BoxOnPlaneSide/R_AddEntitySurface sit in the entity-culling slice another attempt holds. Curve subdivision is too large for this session. The noise field is a pure function of 512 rand() draws and a query, so it has the cleanest boundary of what is left, but it is small and not executed by the demo, so little legacy cost moves. Only the Rust half and its oracle fit; nothing is linked.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing yet: not linked. Once linked: the wobble of noise deformVertexes and noise-driven glow.

**Which C structures were not carried over, and what replaced them?** The static s_noise_table/s_noise_perm arrays and INDEX/VAL macros become a Noise value built from the raw rand() draws and RAND_MAX; lookups are closures over corners, not a macro chain. Not yet replacing the C ones.

**Which quirks were kept, and which test covers each?** Kept: float division of rand()/RAND_MAX (RAND_MAX rounds in f32), double scaling for the table, byte truncation for perm, floor on doubles, f32 LERP order. Covered by noise-field (bit-exact; faults on draws, RAND_MAX, coordinate, floor).

**Which C files left the product build?** None. This attempt replaces no C.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 21.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 66.4 |
| corpus | pass | 0 | 705.6 |
| oracles | pass | 0 | 623.4 |
