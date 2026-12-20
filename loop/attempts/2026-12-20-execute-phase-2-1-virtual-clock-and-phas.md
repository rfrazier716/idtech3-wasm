# Attempt 2026-12-20-execute-phase-2-1-virtual-clock-and-phas

- Branch: `attempt/2026-12-20-execute-phase-2-1-virtual-clock-and-phas`
- Baseline: `b5a3c3f4d9d2`
- Agent: neon-xhigh (exit 3)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Session: `e30b7032-ebda-4f14-9282-c82ceb7e846f`
- Agent time: 1748s
- Tokens: in 0, cache read 12,292,323, cache write ?, out 117,667
- Cost, imputed API-equivalent, not billed (subscription plans): $3.6089 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-20T01:12:10+00:00

Progress (ours vs legacy C): 0.001% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 1.0); 0.011% static LOC proxy (ours 0 + shim 54 vs legacy 501017 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 2.1 virtual clock and Phase 2.4 QVM opcode semantics

Behavior: virtual-clock-and-qvm-opcodes-enabling

Operator-assigned enabling phases 2.1 and 2.4 from docs/fix-plan.md, the last two uncompleted prerequisites before Phase 4.1 (QVM runtime substitution, where VM_CallInterpreted is 18.33% of legacy executed instructions, #3 costliest function, and #1 in substitution order with the narrowest exact-trace boundary). Phase 2.1 unifies wall-clock virtualization under Sys_Milliseconds so CG_MILLISECONDS, G_MILLISECONDS, UI_MILLISECONDS, and GAME_INIT's Com_Milliseconds() seed are deterministic when the harness asks while normal play keeps the real clock, eliminating remaining wall-clock/guest-RNG nondeterminism. Phase 2.4 records OP_CVFI behavior on the C Wasm build (accepted rounding divergence from desktop x86) and pins defined semantics + tests for C-undefined QVM opcodes (div/mod by zero, i32::MIN / -1, oversized shifts, out-of-range float conversion) so Phase 4.1's Rust QVM has an exact executable contract.

Oracle for paths the seeded demo does not exercise: harness/oracles/virtual-clock/check.py (tests CG_MILLISECONDS, G_MILLISECONDS, GAME_INIT Com_Milliseconds() seed, guest PRNG streams + client-side effects across runs with injected wall-clock stall, normal-play real clock, and negative unpinned-clock failure) and harness/oracles/qvm-opcodes/check.py (runs synthetic QVM bytecode on the C Wasm build to verify OP_CVFI positive/negative/halfway/out-of-range/NaN/Inf, i32::MIN / -1 and % -1, oversized/negative shifts, clean ERR_DROP faults + recovery on div/mod by zero, and negative fault checks).

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 0.001 (error +0.001 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.3 |
| build | pass | 0 | 33.5 |
| smoke | pass | 0 | 13.8 |
| seeded-compare | pass | 0 | 80.1 |
| reference-compare | pass | 0 | 39.8 |
| oracles | pass | 0 | 749.5 |
| measure-progress | pass | 0 | 174.0 |
