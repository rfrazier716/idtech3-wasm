# Attempt 2026-12-20-loop-hardening-cost-quota-caps-and-failu

- Branch: `attempt/2026-12-20-loop-hardening-cost-quota-caps-and-failu`
- Baseline: `57dd0b18d4e4`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `721069ac-beb6-4622-a533-d5b498be382e`
- Agent time: 476s
- Tokens: in 1,254, cache read 958,653, cache write 119,439, out 23,104
- Cost, imputed API-equivalent, not billed (subscription plans): $1.6143 (reported by CLI)
- Outcome: eval_failed
- Finished: 2026-12-20T01:25:54+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 0.011% static LOC proxy (ours 0 + shim 54 vs legacy 501017 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Loop hardening: cost caps and failure budget

Behavior: loop-infrastructure

Operator-assigned tooling, no engine behavior change, so it eliminates no legacy instructions. It limits imputed (not billed) spend and repeated failures before more expensive slices are attempted. The diff edits loop/, so the gate needs --allow-gate-changes.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | fail | 1 | 0.1 |
| check-no-assets | skipped | None | 0.0 |
| build | skipped | None | 0.0 |
| smoke | skipped | None | 0.0 |
| seeded-compare | skipped | None | 0.0 |
| reference-compare | skipped | None | 0.0 |
| oracles | skipped | None | 0.0 |
