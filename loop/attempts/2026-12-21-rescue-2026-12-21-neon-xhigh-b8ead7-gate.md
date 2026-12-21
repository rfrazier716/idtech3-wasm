# Attempt 2026-12-21-rescue-2026-12-21-neon-xhigh-b8ead7-gate

- Branch: `attempt/2026-12-21-rescue-2026-12-21-neon-xhigh-b8ead7-gate`
- Baseline: `16405a7f9ac3`
- Agent: claude-opus (exit None)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-21T07:13:50+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 3.814% static LOC proxy (ours 16950 + shim 3088 vs legacy 505328 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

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
| check-no-assets | pass | 0 | 1.0 |
| build | pass | 0 | 156.2 |
| smoke | pass | 0 | 20.8 |
| seeded-compare | pass | 0 | 163.6 |
| reference-compare | pass | 0 | 51.8 |
| oracles | pass | 0 | 2284.3 |
| measure-progress | fail | 1 | 116.5 |
