# Attempt 2026-12-23-claude-sonnet-de5423

- Branch: `attempt/2026-12-23-claude-sonnet-de5423`
- Baseline: `87c77d53249c`
- Agent: claude-sonnet (exit None)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T11:26:19+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.565% static LOC proxy (ours 38061 + shim 9660 vs legacy 509452 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Map restart: whether the operator's map_restart runs, waits, respawns or restarts in place (SV_MapRestart_f head) answered by rust/server

Behavior: 7.1 Server host: operator map_restart decision

The hot legacy functions (huffman increment, COM_ParseExt, VM interpreter, cgame syscalls) sit in entangled systems whose seams are not ready; this continues the server-host operator-command slices with the next small pure rule (map_restart's guard/delay/respawn decision, including atoi wrap quirks). Executed-instruction cost is negligible: the demo types no map_restart.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** An operator typing map_restart sees 'Server is not running.', a delayed restart announced via the warmup configstring, or the slow respawn message; delay parsing keeps musl atoi wrapping.

**Which C structures were not carried over, and what replaced them?** The inline condition ladder of SV_MapRestart_f is replaced by server::map_restart (RestartAsk in, Restart enum out); C keeps clients, VM frames and the spawn.

**Which quirks were kept, and which test covers each?** atoi wrap past 32 bits, unreadable delay = 0 (immediate), pending/same-frame ignored silently, signed overflow of time+delay*1000 wraps; all covered by harness/checks/map-restart.

**Which C files left the product build?** None leave the build; the C head stays under IDT3_C_MAPRESTART as reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 91.4 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 15.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 203.8 |
| checks | pass | 0 | 19.1 |
