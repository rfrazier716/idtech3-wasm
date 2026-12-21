# Attempt 2026-12-19-execute-phase-2-2-toolchain-spike-from-d

- Branch: `attempt/2026-12-19-execute-phase-2-2-toolchain-spike-from-d`
- Baseline: `9eca63bb3326`
- Agent: claude (exit 0)
- Harness: -; provider: -; model: -; effort: -
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-21T04:55:59+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 0.006% static LOC proxy (ours 0 + shim 29 vs legacy 499290 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Toolchain spike: link a Rust static library into ioquake3.wasm (fix plan 2.2)

Behavior: None substituted; enabling work for the QVM runtime slice

Assigned by the operator. The QVM interpreter (17.8% of legacy instructions) is first in the substitution order, but no Rust slice can land until rustc output links with emsdk 6.0.12 and is measurable. Boundary is one function called once from Com_Init; the main risk was the toolchain, not behavior. Linking works. rustc's bundled compiler_builtins had to be removed because the linker used them for the C engine too, and the profile build instruments rustc's LLVM IR with emsdk's clang because rustc has no profiler runtime for this target. The CI criterion is NOT ticked: the workflow step is written but has not run in CI.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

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
| check-no-assets | pass | 0 | 0.2 |
| build | pass | 0 | 123.7 |
| smoke | pass | 0 | 15.4 |
| seeded-compare | pass | 0 | 107.2 |
| reference-compare | pass | 0 | 152.9 |
| oracles | pass | 0 | 0.4 |
| measure-progress | fail | 1 | 265.8 |
