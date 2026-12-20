# Attempt 2026-12-20-corpus-expansion-1-full-simulation-bot-m

- Branch: `attempt/2026-12-20-corpus-expansion-1-full-simulation-bot-m`
- Baseline: `2d86238ab602`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `1fc7e5cc-cf2f-4f1a-b2d9-b6a871934489`
- Agent time: 1762s
- Tokens: in 2,969, cache read 3,576,758, cache write 196,328, out 55,656
- Cost, imputed API-equivalent, not billed (subscription plans): $3.4110 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T16:34:31+00:00

Progress (ours vs legacy C): 78.188% legacy execution eliminated vs fixed baseline (ours share 58.109%, perf ratio 0.5207); 3.023% static LOC proxy (ours 12655 + shim 3082 vs legacy 504821 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Corpus expansion 1: live bot-match ledger oracle and coverage inventory

Behavior: Full live simulation (server, game VM, botlib, loopback, client) as a deterministic ledger; no behavior substituted

Enabling harness work ordered by Ryan 2026-12-20. The progress metric covers only instructions the seeded demo executes; server, game QVM, bots and prediction are unexercised, and they are the high-risk behaviors next in the substitution order (7.1, 7.2, 8.2), which have no oracle. None of the listed top-cost functions is touched: replacing them proves nothing about the paths no check reaches. Boundary is clean: one new file that wraps the two guest syscall entry points plus one-line taps, inert unless harness_match is set.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 78.188 (error +78.188 pts)

## Review questions

**What can a player, guest, or peer observe?** Nothing changes in normal play: the ledger is off unless +set harness_match is given, and BotLib_Rand is rand() then. With it on, the gate now observes what it never did: every usercmd including the bots', bot goals, travel types and weapon choices, all players and linked entities, both guests' memory and trap streams, loopback packets, rendered view, sound starts.

**Which C structures were not carried over, and what replaced them?** None. This attempt replaces no C; it adds a harness file (sv_harness.c) and taps, and no Rust.

**Which quirks were kept, and which test covers each?** No quirk changed. Determinism findings: (1) botlib shared libc rand() with client and renderer, so an extra draw there would change bots; in a harness match it has its own stream. (2) Botlib's clock (reachability budget) was already virtual; time() and clock() remain only in script date macros and a debug function. (3) Guests keep cvar handles, so one more cvar changes guest memory; all runs set the same cvars. (4) The cgame keeps the GL driver name, so its memory hash compares on one machine only. (5) The engine takes 32 + commands and silently drops the rest. (6) This game module never calls BOTLIB_AI_PUSH_GOAL in the match; botlib pushes its own choices. (7) Sounds missing from the pack all register as handle 0 and have no name in this ledger. Tests: bot-match same-seed comparison, golden.json, --negative-test.

**Which C files left the product build?** None.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.9 |
| build | pass | 0 | 31.6 |
| smoke | pass | 0 | 16.1 |
| seeded-compare | pass | 0 | 72.7 |
| reference-compare | pass | 0 | 38.3 |
| oracles | pass | 0 | 1288.5 |
| measure-progress | pass | 0 | 159.8 |
