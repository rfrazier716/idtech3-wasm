# Attempt 2026-12-23-claude-sonnet-846bd3

- Branch: `attempt/2026-12-23-claude-sonnet-846bd3`
- Baseline: `0e02f2967dde`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `4b7d9358-b40a-4fb1-a508-cebf5dd15d86`
- Agent time: 485s
- Tokens: in 60, cache read 2,231,888, cache write 92,717, out 35,124
- Cost, imputed API-equivalent, not billed (subscription plans): $0.9454 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T09:13:32+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.296% static LOC proxy (ours 36896 + shim 9149 vs legacy 508966 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Ban list: who the server turns away and how banaddr/exceptaddr/bandel/exceptdel change the list (supersede refusals, sweeps, delete by address and number, SV_IsBanned) answered by rust/server

Behavior: 7 server simulation host / operator bans

Top-cost legacy entries (huffman, COM_ParseExt, VM interpreter) are already Rust, so cost here is ~0% (ban commands and one connect-time check are not on the demo path). Chosen as an unowned piece of 7.1 with a clean boundary: plain records in, verdict out; C parses text and prints. Low validation risk because the C bodies stay under IDT3_C_BANS and run against the same generated sessions.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** An operator's banaddr/exceptaddr/bandel/exceptdel print the same refusals, additions and deletions, and a connecting address is turned away or let in exactly as before (an exception overrules a ban). Bans file and listbans unchanged.

**Which C structures were not carried over, and what replaced them?** The supersede/sweep/lift loops, the exception recursion in SV_IsBanned and the by-number counting are gone from the product; Rust has Address/Family/Ban values, a BanVerdict enum (Accepted/Covered/Covers) and small predicates (swept, lifted, nth) instead of loops over netadr_t. C keeps serverBans and flattens it into plain records per call.

**Which quirks were kept, and which test covers each?** Kept: out-of-range subnets compare the whole address; loopback matches regardless of subnet; exception only blocked by exceptions, ban by any entry; a new exception that would cover an existing narrower ban is refused; delete by number counts one kind only; sweeps spare exceptions unless the new entry is one. All covered by check generated sessions (edge subnets 0/33/-1/99/129). Known difference: NET_CompareBaseAdrMask's 'bad address type' console line for non-IP ban entries loaded from a ban file is no longer printed.

**Which C files left the product build?** No whole file. The C bodies in SV_AddBanToList, SV_DelBanFromList (sv_ccmds.c) and SV_IsBanned (sv_client.c) are compiled only under IDT3_C_BANS (reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 124.0 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 25.0 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 229.3 |
| checks | pass | 0 | 12.2 |
