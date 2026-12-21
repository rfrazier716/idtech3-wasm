# Attempt 2026-12-21-rescue-2026-12-21-neon-xhigh-0a15b5-agen

- Branch: `attempt/2026-12-21-rescue-2026-12-21-neon-xhigh-0a15b5-agen`
- Baseline: `05e466102cee`
- Agent: claude-opus (exit 1)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `0809cda9-3bbe-4cc3-9d03-e5be708f7bb5`
- Agent time: 682s
- Tokens: in 74, cache read 2,581,205, cache write 115,980, out 38,222
- Cost, imputed API-equivalent, not billed (subscription plans): $2.2088 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-21T09:57:44+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 3.966% static LOC proxy (ours 17780 + shim 3091 vs legacy 505342 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Rescue 2026-12-21-neon-xhigh-0a15b5 (agent died with no work). Read its summary/branch attempt/2026-12-21-neon-xhigh-0a15b5 and the gate failure in loop/logs/, then finish or re-pick the slice on current main. Do not redo work that already merged.

Behavior: None

assigned by operator

Oracle for paths the seeded demo does not exercise: **none declared**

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
| gate-integrity | pass | 0 | 0.0 |
| check-no-assets | pass | 0 | 0.6 |
| build | pass | 0 | 28.7 |
| smoke | pass | 0 | 10.8 |
| seeded-compare | pass | 0 | 75.3 |
| reference-compare | pass | 0 | 38.7 |
| oracles | pass | 0 | 2158.4 |
| measure-progress | fail | 1 | 35.4 |
