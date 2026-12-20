# Attempt 2026-12-19-execute-phase-2-5-harness-coverage-gaps

- Branch: `attempt/2026-12-19-execute-phase-2-5-harness-coverage-gaps`
- Baseline: `68e8fe59c2ae`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `a2e40d8d-6faf-4160-9ff7-72f5dca4bf7b`
- Agent time: 1554s
- Tokens: in 2,504, cache read 2,816,445, cache write 174,256, out 34,634
- Cost, imputed API-equivalent, not billed (subscription plans): $2.6600 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T00:18:47+00:00

Progress (ours vs legacy C): 0.0% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 1.0); 0.01% static LOC proxy (ours 0 + shim 50 vs legacy 500940 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 2.5: harness coverage gaps

Behavior: Gate and measurement coverage (no engine behavior replaced)

Enabling step named by the operator. No legacy cost is eliminated, but every later slice relies on it: the gate did not run merged slice oracles, so a slice on a path the seeded demo misses (server/game QVM, bots, mixer) could regress unnoticed; the profile measurement could be gamed or broken by lost counters; and harness-only JPEG encoding was ranked as engine cost. The boundary is clean: loop/, tools/profile.py, CI and docs only.

Oracle for paths the seeded demo does not exercise: harness/oracles/qvm-traps (game, cgame, ui) is run by the new gate step itself; loop/tests proves that a candidate which breaks or weakens a merged oracle still fails

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 0.0 (error +0.000 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.0 |
| check-no-assets | pass | 0 | 0.2 |
| build | pass | 0 | 33.0 |
| smoke | pass | 0 | 14.0 |
| seeded-compare | pass | 0 | 75.9 |
| reference-compare | pass | 0 | 38.6 |
| measure-progress | pass | 0 | 82.9 |
