# Attempt 2026-12-19-loop-runner-crash-resilience-operator-au

- Branch: `attempt/2026-12-19-loop-runner-crash-resilience-operator-au`
- Baseline: `afd963e8cdb1`
- Agent: neon-xhigh (exit 0)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Agent time: 1035s
- Tokens: in 0, cache read 7,436,594, cache write ?, out 116,576
- Cost, imputed API-equivalent, not billed (subscription plans): $2.8641 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-19T23:09:12+00:00

Progress (ours vs legacy C): -0.0% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 1.0); 0.01% static LOC proxy (ours 0 + shim 50 vs legacy 500940 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Loop runner crash resilience and session resume

Behavior: loop-infrastructure

Operator-authorized gate change to make the eval iteration loop resilient to mid-run crashes and runtime restarts. Adds PID-checked stale lock recovery, idempotent state-machine resume from every non-terminal state without invalid transitions or double-merges, claude/agy session ID capture with exact resume commands, and crash-simulation unit tests. Engine/Rust code is untouched (0.0% legacy execution delta).

Oracle for paths the seeded demo does not exercise: loop/tests/test_loop.py crash-simulation suite covering lock liveness (dead, live, empty, garbage, missing), every state transition on resume, idempotent commit/eval/progress/merge verification, session/conversation ID capture and DB migration, status hints, and CLI resume subcommand.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: -0.0 (error -0.000 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.0 |
| check-no-assets | pass | 0 | 0.2 |
| build | pass | 0 | 33.2 |
| smoke | pass | 0 | 16.9 |
| seeded-compare | pass | 0 | 77.8 |
| reference-compare | pass | 0 | 39.3 |
| measure-progress | pass | 0 | 83.7 |
