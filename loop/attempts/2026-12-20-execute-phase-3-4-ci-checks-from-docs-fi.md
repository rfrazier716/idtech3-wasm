# Attempt 2026-12-20-execute-phase-3-4-ci-checks-from-docs-fi

- Branch: `attempt/2026-12-20-execute-phase-3-4-ci-checks-from-docs-fi`
- Baseline: `f7ee77cd3451`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `b5205251-4e1e-4849-a297-5d9346e6b06e`
- Agent time: 957s
- Tokens: in 1,871, cache read 1,401,895, cache write 142,708, out 59,439
- Cost, imputed API-equivalent, not billed (subscription plans): $2.6183 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T02:36:27+00:00

Progress (ours vs legacy C): 0.001% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 1.0); 0.097% static LOC proxy (ours 424 + shim 61 vs legacy 501017 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 3.4: Rust guardrail checks in CI

Behavior: none substituted; enabling slice for the QVM runtime (order 1)

Operator-assigned. VM_CallInterpreted is 18.33% of legacy executed instructions and first in substitution order, with the narrowest boundary. Its slice will add the first real seams, retired C and Rust code size, so the checks on those have to exist before it. This attempt changes no engine code; the only build change is an extra linker map, and the product is byte-identical, so validation risk is low.

Oracle for paths the seeded demo does not exercise: No engine path changes, so no new slice oracle. The checks have their own tests with at least one seeded violation per rule, some against the real build.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 0.001 (error +0.001 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.3 |
| build | pass | 0 | 33.4 |
| smoke | pass | 0 | 15.2 |
| seeded-compare | pass | 0 | 75.3 |
| reference-compare | pass | 0 | 40.3 |
| oracles | pass | 0 | 549.8 |
| measure-progress | pass | 0 | 84.0 |
