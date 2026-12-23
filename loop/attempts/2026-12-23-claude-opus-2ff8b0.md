# Attempt 2026-12-23-claude-opus-2ff8b0

- Branch: `attempt/2026-12-23-claude-opus-2ff8b0`
- Baseline: `43c0286f4ca0`
- Agent: claude-opus (exit None)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T04:15:21+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 7.323% static LOC proxy (ours 32495 + shim 7625 vs legacy 507743 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Game line of sight: whether the game may see one point from another (SV_inPVS, SV_inPVSIgnorePortals in sv_game.c; trap_InPVS, trap_InPVSIgnorePortals, botlib inPVS) answered by rust/server

Behavior: 7 server simulation host: the game QVM's potentially-visible-set queries (cluster row test, door-closed areas), composed from the Rust collision map

The top legacy costs are already substituted (huffman, COM_ParseExt, the interpreter) or wait for the client host / renderer cutover (CL_CgameSystemCalls, R_AddWorldSurface, RB_*). Inside 7.1 Server host the remaining sv_game.c work that is not ABI plumbing is the sight queries: each one bounced 7 C/Rust crossings (two point leaves, two clusters, an area pair, a PVS row, an area join) and the C read the row with a raw byte index that wanders before the row for a point in solid. Now one crossing. Executed-instruction cost is small; the boundary is clean (two points in, a yes/no out); risk is low and the queries are observed by the CTF match (g_team.c frag bonuses and locations), bot matches (botlib AAS_inPVS) and the server corpus sessions.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** NOT ANSWERED

**Which C structures were not carried over, and what replaced them?** NOT ANSWERED

**Which quirks were kept, and which test covers each?** NOT ANSWERED

**Which C files left the product build?** NOT ANSWERED

A slice without a real answer to the second question goes back.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 49.7 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 21.2 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 201.5 |
| checks | pass | 0 | 6.0 |
