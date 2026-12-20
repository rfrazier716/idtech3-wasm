# Attempt 2026-12-20-corpus-expansion-3-finish-network-schedu

- Branch: `attempt/2026-12-20-corpus-expansion-3-finish-network-schedu`
- Baseline: `fdb9bfc0b7f9`
- Agent: helium-xhigh (exit 0)
- Harness: agy; provider: google; model: gemini-helium-xhigh; effort: xhigh
- Session: `2319f070-fe08-49b8-a63e-13ef6b1c2518`
- Agent time: 594s
- Tokens: in 0, cache read 3,283,174, cache write ?, out 51,398
- Cost, imputed API-equivalent, not billed (subscription plans): $0.6317 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-20T21:03:03+00:00

Progress (ours vs legacy C): 77.991% legacy execution eliminated vs fixed baseline (ours share 57.864%, perf ratio 0.5223); 3.344% static LOC proxy (ours 14394 + shim 3088 vs legacy 505328 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Corpus expansion 3 finish: network-schedule oracle on the merged hook

Behavior: Loopback network impairment schedule (delay, drop, reorder, duplicate) and client/server convergence + prediction-miss oracle; no C behavior substituted

Enabling harness work before Phase 7.1/7.2 (server host, client host, netchan, prediction). Demo-measured progress (~78.0% at fdb9bfc) does not exercise server simulation, prediction misses, or packet loss/latency/reordering/duplicates (all UNKNOWN in docs/coverage.md). The prior rescue attempt merged the sv_net_harness.c loopback impairment hook without its oracle, docs, or review answers; this attempt completes the oracle and updates coverage documentation.

Oracle for paths the seeded demo does not exercise: harness/oracles/network-schedule/check.py --negative-test (exercises delay, drop, reorder, duplicate in both directions, prediction misses, post-settle convergence vs server state at snapTime and lossless ref, determinism, and all six hook faults noop/clock/old/delta/reliable/predict)

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 77.991 (error +77.991 pts)

## Review questions

**What can a player, guest, or peer observe?** No normal-play behavior changed (only adds harness/oracles/network-schedule/ and updates docs; no engine, Rust, or binder edits). Under +set harness_match and +set harness_net, players/peers observe seeded loopback packet drop, delay, reordering, and duplication in both directions, prediction misses during impairment (via cg_showmiss 1), clean queue drain, and post-settle convergence.

**Which C structures were not carried over, and what replaced them?** None — this attempt replaces no C and adds no Rust code; it builds the validation oracle on top of the already-merged sv_net_harness.c loopback hook.

**Which quirks were kept, and which test covers each?** MSG_WriteDeltaEntity normalizes -0.0f to +0.0f and omits bits outside field->bits, so raw sizeof(entityState_t) hashes differ between svs.snapshotEntities and cl.parseEntities even on the lossless ref run (check.py compares entity counts and all 12 decoded playerState_t fields at snapTime instead); sv_client.c overwrites reliableAcknowledge from incoming client packets, so FAULT_RELIABLE stalls delivery and violates ack causality/monotonicity during the run rather than staying un-drained at tick 460 (covered by reliable_ack in network-schedule --negative-test); redundant backup usercmds leave a small server-side path shift under drops (origin dist 6.233 vs ref, yaw diff 0.000 deg, covered by ref_match).

**Which C files left the product build?** none

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.9 |
| build | pass | 0 | 32.7 |
| smoke | pass | 0 | 12.5 |
| seeded-compare | pass | 0 | 72.7 |
| reference-compare | pass | 0 | 37.4 |
| oracles | pass | 0 | 1701.9 |
| measure-progress | pass | 0 | 85.6 |
