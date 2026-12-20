# Attempt 2026-12-20-claude-opus-5ca6de

- Branch: `attempt/2026-12-20-claude-opus-5ca6de`
- Baseline: `ef69942df888`
- Agent: claude-opus (exit 1)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `d14111b7-f9d9-46ee-b455-6a5dd9f18d5d`
- Agent time: 549s
- Tokens: in 1,403, cache read 1,125,813, cache write 201,172, out 49,772
- Cost, imputed API-equivalent, not billed (subscription plans): $2.8356 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T14:45:57+00:00

Progress (ours vs legacy C): 79.216% legacy execution eliminated vs fixed baseline (ours share 59.278%, perf ratio 0.5104); 3.024% static LOC proxy (ours 12655 + shim 3073 vs legacy 504397 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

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
| check-no-assets | pass | 0 | 0.7 |
| build | pass | 0 | 34.1 |
| smoke | pass | 0 | 14.8 |
| seeded-compare | pass | 0 | 71.6 |
| reference-compare | pass | 0 | 37.2 |
| oracles | pass | 0 | 1081.2 |
| measure-progress | pass | 0 | 104.3 |
