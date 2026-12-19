# Attempt 2026-12-19-repair-attempt-2-complete-phase-1-of-the

- Branch: `attempt/2026-12-19-repair-attempt-2-complete-phase-1-of-the`
- Baseline: `343c597b09fe`
- Agent: claude (exit 0)
- Outcome: merged
- Finished: 2026-12-19T20:45:45+00:00

Progress (ours vs legacy C): -7233.056% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 73.3306); 0.002% static LOC proxy (ours 0 + shim 12 vs legacy 499280 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Complete fix plan phase 1: full plan, decisions, loop tests, corrected progress baseline

Behavior: Demo / ledger (the validator)

Assigned by the operator. Enabling work; no behavior is substituted and engine code is untouched. The frozen progress baseline was invalid: the counter dump used a 48-byte record stride where this compiler writes 56, so about five in six functions were missing and every cost ranking drawn from it was wrong. Corrected baseline: 39,744,828,076 legacy instructions, 108,697,048 calls, identical over two runs, 0.000% progress over two further runs, interpreter 17.8%. All 26 loop tests pass. NOTE: the measured progress recorded for this attempt is meaningless, because the gate measures it with the previous commit's profile.py and invalid baseline.

Oracle for paths the seeded demo does not exercise: Not applicable: no engine behavior changes. Gate and accounting changes are covered by loop/tests.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: -7233.056 (error -7233.056 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.0 |
| check-no-assets | pass | 0 | 0.4 |
| build | pass | 0 | 11.3 |
| smoke | pass | 0 | 17.8 |
| seeded-compare | pass | 0 | 92.4 |
| reference-compare | pass | 0 | 48.4 |
| measure-progress | pass | 0 | 96.9 |
