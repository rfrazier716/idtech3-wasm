# Attempt 2026-12-20-claude-opus-dd80fa

- Branch: `attempt/2026-12-20-claude-opus-dd80fa`
- Baseline: `d2b20a4b8d32`
- Agent: claude-opus (exit 1)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `63b24634-b133-4c8e-9860-1ae0e400404d`
- Agent time: 309s
- Tokens: in 938, cache read 612,880, cache write 210,654, out 34,951
- Cost, imputed API-equivalent, not billed (subscription plans): $2.5106 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T08:16:29+00:00

Progress (ours vs legacy C): 51.308% legacy execution eliminated vs fixed baseline (ours share 36.286%, perf ratio 0.7642); 1.005% static LOC proxy (ours 4038 + shim 1062 vs legacy 502320 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 5.2: collision and visibility in Rust

Behavior: 7. BSP collision / trace (cm_load.c, cm_trace.c, cm_patch.c, cm_test.c, cm_polylib.c), substitution order #4

Earliest unsubstituted behavior in the order now that the QVM runtime, codec and filesystem are in Rust. Cheap in the demo (none of its functions is in the top list), so the pick rests on order and risk: server host, prediction and bots all depend on it, and its epsilon quirks are movement feel. The expensive entries left are not ready: COM_ParseExt is inside renderer shader scripts (#6) and script parsing (#9), CL_CgameSystemCalls is the client host (#8), the rest is the renderer. Clean boundary: callers use only CM_* functions with plain vectors and integer handles; clipMap_t never leaves cm_*.c.

Oracle for paths the seeded demo does not exercise: harness/oracles/collision: the C files and the Rust crate answer the same recorded and generated queries on real and generated maps

Predicted progress delta: 0.5% legacy eliminated. Actual measured: 51.308 (error +50.808 pts)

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
| build | pass | 0 | 38.7 |
| smoke | pass | 0 | 20.3 |
| seeded-compare | pass | 0 | 95.5 |
| reference-compare | pass | 0 | 48.3 |
| oracles | pass | 0 | 801.8 |
| measure-progress | pass | 0 | 105.3 |
