# Attempt 2026-12-20-corpus-expansion-4-more-bot-matches-oa-s

- Branch: `attempt/2026-12-20-corpus-expansion-4-more-bot-matches-oa-s`
- Baseline: `0ef1ec935493`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `ce578fd8-e657-4b02-aecd-596c690d05b7`
- Agent time: 737s
- Tokens: in 82, cache read 3,130,008, cache write 93,146, out 26,717
- Cost, imputed API-equivalent, not billed (subscription plans): $1.9058 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T21:52:49+00:00

Progress (ours vs legacy C): 77.991% legacy execution eliminated vs fixed baseline (ours share 57.863%, perf ratio 0.5223); 3.344% static LOC proxy (ours 14394 + shim 3088 vs legacy 505328 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Corpus expansion 4: more bot matches (oa_shouse, seed 4242, skills 1-5) + wasm size-budget repair

Behavior: Simulation corpus: live server/game/botlib matches on a second map and seed (coverage, no substitution); guardrail size budget repair

No C retired, so 0 executed-instruction progress. Coverage before Phase 7.1: the server host, game and botlib are only checked by one aggressor match at one seed; oa_shouse (lava, bobbing platforms) and skill 1/5 bots were UNKNOWN. Validation risk of 7.1 is the reason: a second map and seed catch a server-host rewrite that happens to match one golden. Boundary: new sibling oracle reusing bot-match's ledger hooks, no engine change. Also repairs CI red: ioquake3.wasm 2,408,081 local / 2,408,461 CI > 2,405,000 from the merged sv_net_harness.c hook (4,047 bytes of -Oz code plus strings per the linker map), which must ship because the gate's oracles play the product build; budget raised to 2,410,000 with the reason in rust/guardrails.toml.

Oracle for paths the seeded demo does not exercise: harness/oracles/bot-match-maps: oa_shouse seed 1337 (skills 1,2,4,5) and aggressor seed 4242 (skills 1,5,1,5), 1,200 ticks each, played twice (byte-identical), coverage (bot-match's checks + obituaries; on shouse moving platforms and a lava death), goldens; --negative-test: engine faults goal and entity on oa_shouse, wrong seed, wrong map, ledger tampering above and below tolerance, frozen bots, truncated match. ~4 min.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 77.991 (error +77.991 pts)

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for a player: no engine or Rust code changed. The guardrail size budget is 2,410,000 bytes (was 2,405,000), restoring a green CI guardrail check for the shipped 2,408,081-byte (local) / 2,408,461-byte (CI) wasm.

**Which C structures were not carried over, and what replaced them?** None: the attempt replaces no C. It adds a corpus oracle and raises a budget.

**Which quirks were kept, and which test covers each?** No quirk changed. Recorded as observations: on oa_shouse all four lava deaths are the scripted local player (no bot enters the lava); nobody stands on a platform in the once-a-second snapshots; bots choose only walk and walk-off-ledge travel. The ledger lacks means of death, so obituaries are read from the cgame console (CG_Obituary); their count equals the persistant death counts in both matches. Covered by bot-match-maps coverage checks and goldens.

**Which C files left the product build?** None.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.8 |
| build | pass | 0 | 33.5 |
| smoke | pass | 0 | 13.8 |
| seeded-compare | pass | 0 | 75.3 |
| reference-compare | pass | 0 | 39.6 |
| oracles | pass | 0 | 1935.0 |
| measure-progress | pass | 0 | 87.2 |
