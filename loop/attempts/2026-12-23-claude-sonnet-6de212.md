# Attempt 2026-12-23-claude-sonnet-6de212

- Branch: `attempt/2026-12-23-claude-sonnet-6de212`
- Baseline: `51acf84d5f06`
- Agent: claude-sonnet (exit None)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T06:32:15+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 7.697% static LOC proxy (ours 34214 + shim 8163 vs legacy 508164 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Client moves intake: whether a packet's usercmds are read, whether the client may be moved (pure gate, entering the game), and which of them run (SV_UserMove) answered by rust/server

Behavior: 4 server simulation host (order 7) / client message intake: usercmd count sanity, pure-server cp gate, first-move world entry, due-move selection by server time

Hot functions (huffman, COM_ParseExt, VM interpreter) are already retired, so cost does not discriminate. The server host is the system in progress; SV_UserMove is the remaining inbound decision logic next to the packet header and reliable-command slices just merged. Boundary is narrow: ints in, verdict and bitmask out; C keeps usercmd decoding and the actions (resend, enter world, drop, think). Validation: bot-match and server-lifecycle corpus sessions run every client move, so a wrong set of due moves diverges immediately.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A client's moves are executed oldest first once each; moves from before a map_restart or already run are skipped; a packet with 0 or >32 moves is ignored with a console message; a primed client enters the game on its first move; on a pure server a client with no cp command is resent the gamestate (if in game) or ignored, and one with a failed cp is dropped as 'Cannot validate pure client!'.

**Which C structures were not carried over, and what replaced them?** The inline sv_pure/pureAuthentic/gotCP/state conditionals and the per-move serverTime comparison loop against cl->lastUsercmd are replaced by server::Mover::gate returning a Gate enum and server::due returning a bit set over a slice of times; C keeps decoding, EnterWorld, drop, resend and SV_ClientThink.

**Which quirks were kept, and which test covers each?** Moves newer than the packet's last are skipped (pre map_restart), equal times skipped (moves_newer_than_the_last..., a_move_that_does_not_advance_the_clock_is_skipped); a primed client enters before a failed pure client is dropped (a_pure_client_that_failed_is_dropped_after_entering); entering move counts as already run (entering_counts_the_first_move_as_run); delta base cleared for idle clients (an_impure_server_moves_whoever_is_in). The post-enter state recheck is folded into the gate (EnterWorld always sets ACTIVE) and SV_ClientThink keeps its own state guard.

**Which C files left the product build?** None whole; the body of SV_UserMove in sv_client.c is compiled out under IDT3_C_INTAKE. Seams idt3_rs_sv_move_count, _gate, _due removed by the 7.1 Server host cutover.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 60.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 15.1 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 207.1 |
| checks | pass | 0 | 0.4 |
