# Attempt 2026-12-20-neon-xhigh-d8fe6f

- Branch: `attempt/2026-12-20-neon-xhigh-d8fe6f`
- Baseline: `f5e0e9adbad9`
- Agent: neon-xhigh (exit 3)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Session: `706176fc-8148-4449-8641-7bb355fe12f9`
- Agent time: 1747s
- Tokens: in 0, cache read 16,003,623, cache write ?, out 178,841
- Cost, imputed API-equivalent, not billed (subscription plans): $5.0832 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-20T09:06:02+00:00

Progress (ours vs legacy C): 52.62% legacy execution eliminated vs fixed baseline (ours share 38.057%, perf ratio 0.7649); 1.831% static LOC proxy (ours 7611 + shim 1769 vs legacy 502803 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 5.2: BSP collision and visibility in Rust

Behavior: 7. BSP collision / trace (cm_load.c, cm_trace.c, cm_patch.c, cm_test.c, cm_polylib.c), substitution order #4

Earliest unsubstituted behavior in the substitution order now that QVM runtime (4.1), snapshot codec (4.2), and pk3 filesystem (5.1) are in Rust; the previous attempt crashed early leaving uncompiled scaffolding in rust/collision and rust/formats. In the seeded demo CM_TraceThroughLeaf is 0.55% of baseline legacy instructions and the other CM_* functions add ~0.6-0.8% (~1.2% total); the bigger remaining hotspots (COM_ParseExt 24.9%, CL_CgameSystemCalls 7.05%, renderer) belong to later slices (#6, #8, #9). Collision unblocks server host (#7), prediction (#8), and bots (#10), has a clean narrow boundary (CM_* functions taking plain vectors and integer handles; clipMap_t never escapes cm_*.c), and its float/epsilon/patch/capsule quirks are movement-critical. Also brings rust/Cargo.lock and rust/DEPENDENCIES.md (miniz_oxide/adler2 from 5.1) back into guardrail compliance.

Oracle for paths the seeded demo does not exercise: harness/oracles/collision: compares C cm_*.c against Rust collision+binder on real OpenArena maps and synthetic test maps covering box/point/capsule traces, transformed/rotated submodels, patches, bevels, zero-length traces, starts in solid, point contents, leaf/box queries, PVS, area portals, model bounds, entity string, debug surface, and malformed BSP errors; includes --negative-test with a do-nothing stub and targeted fault injection.

Predicted progress delta: 1.2% legacy eliminated. Actual measured: 52.62 (error +51.420 pts)

## Review questions

**What can a player, guest, or peer observe?** NOT ANSWERED

**Which C structures were not carried over, and what replaced them?** NOT ANSWERED

**Which quirks were kept, and which test covers each?** NOT ANSWERED

**Which C files left the product build?** NOT ANSWERED

A slice without a real answer to the second question goes back.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.9 |
| build | pass | 0 | 36.8 |
| smoke | pass | 0 | 16.6 |
| seeded-compare | pass | 0 | 89.6 |
| reference-compare | pass | 0 | 48.4 |
| oracles | pass | 0 | 820.8 |
| measure-progress | pass | 0 | 100.2 |
