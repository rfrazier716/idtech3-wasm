# Attempt 2026-12-23-claude-opus-54d7ee

- Branch: `attempt/2026-12-23-claude-opus-54d7ee`
- Baseline: `4cc5adf3f264`
- Agent: claude-opus (exit None)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T07:39:40+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.0% static LOC proxy (ours 35611 + shim 8609 vs legacy 508548 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Connection challenges: the server's book of challenge numbers per address -- which entry a getchallenge takes (same address reused, at most half the book per address, else the oldest evicted), the number issued, the connect-time lookup and the ping refusal (sv_minPing/sv_maxPing, LAN exemption, the silent repeat after a refusal), the authorize-server reply lookup, and the entry a dropped client frees (SV_GetChallenge, SV_DirectConnect, SV_AuthorizeIpPacket, SV_DropClient) answered by rust/server

Behavior: 4 server simulation host (order 7) / connection admission: the challenge table

The top-cost legacy functions (huffman, COM_ParseExt, the VM interpreter) are already answered by Rust, so cost does not discriminate between the remaining 7.1 pieces; challenges run once per connect (~0% of executed instructions). 7.1 Server host is the system in progress (order 7) and the challenge book is its next narrow, unowned piece with a clean boundary: an address and a few numbers in, a verdict out, no C pointers kept. It removes svs.challenges (2048 x challenge_t, ~100 KiB of C state) and four scans over it from C. Validation risk is low: rand() consumption stays in C in the same order (the issued number feeds rand state the bot matches depend on), the loopback client's getchallenge and its drop run in every corpus session that connects, and the non-local paths (lookup, ping refusals, eviction, multi-cap, authorize) are covered by unit tests against the C rules.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A connecting peer observes the challengeResponse number (rand-derived, unchanged), whether its connect is accepted or refused with 'No or bad challenge', 'Server is for high/low pings only', or silently after a prior refusal, and the 'Client N connecting with P challenge ping' console line (N is the book entry). The engine rand stream (consumed twice per getchallenge, in C, same order) feeds the bot matches.

**Which C structures were not carried over, and what replaced them?** challenge_t and svs.challenges[MAX_CHALLENGES] (a fixed 2048-entry C array of netadr_t+ints scanned linearly with NET_CompareAdr) are gone from the product. Rust keeps a server::Challenges book: Vec of entries grown on demand up to 2048 (a fresh server holds none, where C kept a zeroed 100 KiB array), each holding a Peer (kind, address bytes, port) with its own equality rule instead of netadr_t, and answers typed verdicts (Admission::{Unknown, Refused, TooLow, TooHigh, Admitted}) instead of the caller poking challengeptr fields. Unused entries are modelled as an empty slot with time 0 so oldest-eviction order matches the zeroed C array.

**Which quirks were kept, and which test covers each?** Kept: an entry already marked connected is not reused by a new getchallenge from the same address but still counts for eviction (test a_connected_entry_is_not_reused); after half the book (1024) holds an address the search stops and the address takes the oldest entry seen so far (test the_per_address_cap_stops_the_search); eviction picks the first entry with the smallest time, unused entries first (test the_oldest_entry_is_evicted_first); a refused connect latches and later connects with the same number are dropped silently until a new getchallenge (test a_refusal_is_silent_until_asked_again); ping limits compare an int ping against float cvars and 0 disables (test ping_limits_and_lan); a drop clears the first entry matching the address, connected or not (test a_drop_frees_the_first_match); loopback addresses equal regardless of port, bot/bad addresses never equal (test address_equality); the authorize reply matches by number alone, first entry wins (test authorize_lookup). Not kept: NET_CompareBaseAdr's 'bad address type' console print when two bad-typed addresses are compared; no path compares such addresses in the book.

**Which C files left the product build?** No whole file leaves; the challenge-table code in sv_client.c (SV_GetChallenge slot search, SV_DirectConnect lookup and ping checks, SV_AuthorizeIpPacket lookup, SV_DropClient clearing) is compiled only under IDT3_C_CHALLENGES (reference) and svs.challenges is no longer in the product.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 78.9 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 22.9 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 203.1 |
| checks | pass | 0 | 0.3 |
