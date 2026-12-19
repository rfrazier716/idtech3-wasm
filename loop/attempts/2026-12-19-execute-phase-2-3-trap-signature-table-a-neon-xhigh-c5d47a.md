# Attempt 2026-12-19-execute-phase-2-3-trap-signature-table-a-neon-xhigh-c5d47a

- Branch: `attempt/2026-12-19-execute-phase-2-3-trap-signature-table-a-neon-xhigh-c5d47a`
- Baseline: `4aa5f1b759c7`
- Agent: neon-xhigh (exit 3)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Agent time: 1745s
- Tokens: in 0, cache read 15,675,344, cache write ?, out 125,114
- Cost, imputed API-equivalent, not billed (subscription plans): $4.2280 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-19T22:38:56+00:00

Progress (ours vs legacy C): -0.0% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 1.0); 0.01% static LOC proxy (ours 0 + shim 50 vs legacy 500940 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 2.3: Trap signature table and QVM transcripts (game, cgame, ui)

Behavior: qvm-runtime-enabling

Phase 2.3 is the direct prerequisite for substituting the QVM interpreter (order #1, VM_CallInterpreted is 17.80% of legacy executed instructions, #3 most expensive function, and has the narrowest exact-trace boundary). Recording complete trap transcripts with guest memory writes for game (live server + bots), cgame (seeded demo), and ui (scripted menu), backed by one canonical trap signature table and a debug-mode full-memory hash verifier, eliminates server/game/ui blindness before the Rust QVM slice lands.

Oracle for paths the seeded demo does not exercise: harness/oracles/qvm-traps/record.py + test_table.py: verifies 100% trap table coverage vs C headers/switch statements, records deterministic transcripts for game (live server on aggressor with bots), cgame (seeded demo088-test1), and ui (scripted menu), verifies 0 unpredicted guest memory writes in debug hash mode, proves debug mode catches unpredicted writes via fault injection, and confirms recording twice yields byte-for-byte identical transcripts.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: -0.0 (error -0.000 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.0 |
| check-no-assets | pass | 0 | 0.2 |
| build | pass | 0 | 30.8 |
| smoke | pass | 0 | 13.5 |
| seeded-compare | pass | 0 | 74.3 |
| reference-compare | pass | 0 | 37.9 |
| measure-progress | pass | 0 | 83.0 |
