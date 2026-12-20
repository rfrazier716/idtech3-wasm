# Attempt 2026-12-20-corpus-expansion-3-rescue-finish-network

- Branch: `attempt/2026-12-20-corpus-expansion-3-rescue-finish-network`
- Baseline: `7afc9bff2151`
- Agent: neon-xhigh (exit None)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Session: `df8ad350-93ec-466e-a4ea-cec9f4391dca`
- Agent time: -
- Tokens: in 0, cache read 2,534,763, cache write ?, out 43,263
- Cost, imputed API-equivalent, not billed (subscription plans): $1.0292 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-20T20:19:45+00:00

Progress (ours vs legacy C): 77.991% legacy execution eliminated vs fixed baseline (ours share 57.864%, perf ratio 0.5223); 3.344% static LOC proxy (ours 14394 + shim 3088 vs legacy 505328 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Corpus expansion 3 rescue: deterministic network-schedule loopback hook and convergence oracle

Behavior: Loopback network impairment schedule (delay, drop, reorder, duplicate) and client/server convergence + prediction-miss oracle; no C behavior substituted

Enabling harness work before Phase 7.1/7.2 (server host, client host, netchan, prediction). Demo-measured progress (~78.2%) does not exercise server, prediction misses, or packet loss/latency/reordering/duplicates (all UNKNOWN in docs/coverage.md). Salvages the non-building partial hook from kept branch commit cc33a61 (which double-included bg_public.h via server.h + client.h), builds and verifies the Wasm engine first, then delivers harness/oracles/network-schedule/ with convergence and negative-test fault checks.

Oracle for paths the seeded demo does not exercise: harness/oracles/network-schedule/check.py --negative-test (exercises delay, drop, reorder, duplicate in both directions, prediction misses, post-settle convergence, determinism, and negative-test faults)

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 77.991 (error +77.991 pts)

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
| check-no-assets | pass | 0 | 0.8 |
| build | pass | 0 | 96.7 |
| smoke | pass | 0 | 17.2 |
| seeded-compare | pass | 0 | 75.0 |
| reference-compare | pass | 0 | 39.1 |
| oracles | pass | 0 | 1505.8 |
| measure-progress | pass | 0 | 172.4 |
