# Attempt 2026-12-23-claude-sonnet-24fb09

- Branch: `attempt/2026-12-23-claude-sonnet-24fb09`
- Baseline: `2ee7ea9e7d90`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `d95de62a-be73-4fc6-a1a5-5c1f2b093d15`
- Agent time: 418s
- Tokens: in 50, cache read 1,694,935, cache write 78,994, out 20,913
- Cost, imputed API-equivalent, not billed (subscription plans): $0.6947 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T09:26:01+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.326% static LOC proxy (ours 37005 + shim 9228 vs legacy 509031 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Seat lookup: which player an operator's handle or number names (SV_GetPlayerByHandle, SV_GetPlayerByNum) answered by rust/server

Behavior: 7 server simulation host / operator player commands

Top-cost legacy (huffman, COM_ParseExt, VM interpreter) is already Rust and the rest is renderer/cgame, so cost here is ~0%: the lookup runs only on operator commands, not on the demo path. Chosen as a small unowned piece of 7.1 with a clean boundary (names and occupancy in, seat out; C keeps clients and prints) that kick, clientkick, banClient, tell and the ban-by-number command all use. Low validation risk: the C bodies stay under IDT3_C_SEATS and run against the same generated sessions.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** An operator's kick/clientkick/banClient/tell/ban-by-number picks the same player, and the same refusals are printed (no player specified, not on the server, bad slot number, bad client slot, not active).

**Which C structures were not carried over, and what replaced them?** The digit-scan loops, atoi calls, the per-seat Q_CleanStr copy-and-compare loop and the three-way number checks are gone from the product; Rust has a Named enum (Taken/Empty/OutOfRange/NotANumber), plain_name and by_handle/by_number over a slice of Option<name>. C copies names and occupancy into flat buffers per call.

**Which quirks were kept, and which test covers each?** Kept: empty handle means seat 0; digits that miss a seat are then tried as a name (seat named '3'); long digit strings wrap like atoi; color codes (^ plus alphanumeric) and non-printable bytes are removed before the clean-name compare; ASCII-only case folding; first match wins. All covered by seat-lookup generated sessions (9 of 9 faults caught, do-nothing library caught).

**Which C files left the product build?** No whole file. The bodies of SV_GetPlayerByHandle and SV_GetPlayerByNum (sv_ccmds.c) compile only under IDT3_C_SEATS (reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 76.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 23.6 |
| artifact-guardrails | pass | 0 | 0.6 |
| corpus | pass | 0 | 216.3 |
| checks | pass | 0 | 9.5 |
