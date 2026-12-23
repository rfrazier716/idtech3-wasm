# Attempt 2026-12-23-claude-opus-eb803c

- Branch: `attempt/2026-12-23-claude-opus-eb803c`
- Baseline: `8288c07b60ae`
- Agent: claude-opus (exit None)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T07:22:38+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 7.896% static LOC proxy (ours 35159 + shim 8425 vs legacy 508365 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Reliable server commands: a seat's outbox of commands the client must run -- when a command is queued (not before the gamestate is primed; over 1022 bytes never), the 64-command window and the overflow drop, what each sequence reads back (for the snapshot, the move key, the legacy netchan key and the bot console) (SV_AddServerCommand, SV_SendServerCommand) answered by rust/server

Behavior: 4 server simulation host (order 7) / server commands: the reliable command queue per client slot

The top-cost legacy functions (huffman, COM_ParseExt, the VM interpreter) are already answered by Rust, so cost does not discriminate; SV_AddServerCommand runs a few thousand times per match (~0%). 7.1 Server host is the system in progress and the server-command queue is its next narrow unowned part: plain text in, a ring per seat out, readers only by sequence number. Rust takes the texts out of client_t (64 x 1 KiB per client) and decides admission and the overflow; C keeps the sequence counters, the drop and the prints. Validation is strong in the corpus: every print/cs/scores/chat the game QVM sends goes through the queue, the client's usercmd key hashes the acknowledged command text (a wrong text garbles moves), and bots read the queue as their console (SV_BotGetConsoleMessage), so bot-match/server-lifecycle/ctf ledgers see any drift; unit tests cover the window edge, the lost-gamestate case, truncation and the 1022 cap no session reaches.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** NOT ANSWERED

**Which C structures were not carried over, and what replaced them?** NOT ANSWERED

**Which quirks were kept, and which test covers each?** NOT ANSWERED

**Which C files left the product build?** NOT ANSWERED

A slice without a real answer to the second question goes back.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 76.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 15.8 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 202.5 |
| checks | pass | 0 | 0.3 |
