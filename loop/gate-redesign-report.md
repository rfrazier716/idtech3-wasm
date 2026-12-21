# Gate redesign report — 2026-12-21

Loop remained paused throughout. Implementation by Opus (pulled mid-run to save
budget), verification completed deterministically by operator scripts.

## Commits (pushed to main)
- d5ef37e M0-M1 + corpus S1 (t0 goldens), admission noop, parallel checks
- ba5e293 build_engine finds emsdk in ~/.emsdk
- e8bbe50 rescue jobs in DB, main lane measure-progress, timeouts by tier, docs
- 000f0a0 sweep lane, guardrails flag

## What changed
- Admission: empty-diff/noop attempts finalize without gate (was ~40m each).
- Corpus S1: seeded demo vs t0 goldens recorded once, replaces smoke +
  seeded-compare + reference-compare per attempt (~50-62s).
- Deterministic checks run parallel, longest-first, stop on first failure;
  negative tests and determinism re-runs moved out of per-attempt path
  (sweep lane: every 8 merges / 12h, loop/sweep.py).
- rust-guardrails now gate-enforced (was agent self-run only).
- Rescue jobs persisted in DB queue (was in-memory; stranded JPEG rescue).
- Agent timeouts by tier; measure-progress off eval lane.

## Regression replay (gate-regress, verdict vs original)
| Entry | Expected | Verdict | New | Old gate |
|---|---|---|---|---|
| c31248 inPVS merge | pass | pass | 13.8m | 40.4m |
| rescue 1ca39f (PVR) | pass | pass | 14.2m | 39.2m |
| rescue b8ead7 | pass | pass | 14.0m | 46.6m |
| rescue 0a15b5 | pass | pass | 13.5m | 39.1m |
| JPEG 5d9382 kept branch | fail | fail (guardrails: image-jpeg README lacks negative-test doc) | 0.1m | 43.2m |
| 5x noop Neon/Helium | noop | noop | 0.0m | ~40m each |
| mutant compile-error | fail | fail (guardrails) | 0.1m | - |
| mutant nop-sound-mixer | fail | fail (checks) | 13.2m | - |
| mutant snapshot-delta | fail | fail (corpus) | 0.9m | - |
| mutant dropped-bot-goal | fail | fail (checks) | 4.8m | - |

All 14 entries match expected verdict. Passing attempts: ~14m vs ~40m
(2.9x). Checks step ~12.5m parallel vs 36.7m serial.

Note: first replay batch run by operator without cargo/emsdk on PATH failed
impact-marks binder build (exit 127) — environment, not gate. Rerun with
PATH sourced passed. Driver environment already sources emsdk.

## Tests
loop unit tests: 128 ran, OK.

## Remaining (plan M2+)
- Corpus sessions S2-S8 folding browser checks into fixed sessions.
- Unit tier: differential checks as cargo test vs recorded goldens.
- Rename harness/oracles -> harness/checks (terminology).
- Affected-check selection / content-hash caching to reach ~11m target;
  current ~14m is parallel full checks, still grows slowly per slice.
- JPEG slice rescue: add oversized fixture + README negative-test doc,
  re-gate under new gate (~14m).
