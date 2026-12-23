# Attempt 2026-12-23-rescue-2026-12-23-claude-opus-752cdb-age

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-opus-752cdb-age`
- Baseline: `5bad2c1eee18`
- Agent: claude-opus (exit None)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T08:04:48+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.088% static LOC proxy (ours 35998 + shim 8767 vs legacy 508682 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Browser answers: what a server tells a server list that asks getinfo or getstatus -- the echoed challenge and the 128-byte limit, public-seat and human counts, the optional keys (voip, minPing, maxPing, game), the player roster and where it stops, and the console notes for values an info string refuses (SVC_Info, SVC_Status) answered by rust/server

Behavior: 4 server simulation host (order 7) / connectionless queries: browser answers

Rescue of 752cdb, which died before choosing a task and left no commits, so the slice is picked fresh on current main. The top-cost legacy functions (huffman, COM_ParseExt, the VM interpreter) are already answered by Rust; cost does not tell the remaining 7.1 pieces apart, and getinfo/getstatus run only when something queries the server (~0% of executed instructions). 7.1 Server host is the system in progress and the browser answers are its next narrow, unowned piece with the cleanest boundary left in sv_main.c: plain values and seat summaries in, a text answer out, no C state kept. Flood control (Rust Bucket) and the single-player gate stay as they were in front of it. Validation risk is low: nothing consumes rand, the answer is pure text, and unit tests pin the C rules.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A server list or master server that sends getinfo/getstatus sees the infoResponse/statusResponse text: the echoed challenge (none for one over 128 bytes), clients/g_humanplayers counted over public seats, sv_maxclients as public seats, protocol, hostname, mapname, gametype, pure, g_needpass, voip/minPing/maxPing/game only when set, and in the status answer the serverinfo plus one 'score ping "name"' line per occupied seat. The server console sees the yellow 'Can't use keys or values with a ...' line or 'Info string length exceeded' when a value cannot go in. Single-player silence and flood control are unchanged.

**Which C structures were not carried over, and what replaced them?** The two fixed C stack buffers (char infostring[MAX_INFO_STRING], char status[MAX_MSGLEN], char player[1024]) built in place with Info_SetValueForKey/Com_sprintf/va and strcpy offsets, and the direct walk over svs.clients reading client_t and playerState_t inside the answer, are gone from the product. Rust composes the answer from a plain Facts value and a slice of Sitter seat summaries (present, bot, score, ping, name) into a Vec, using netcode::info for the info string; refusals that C printed from inside Info_SetValueForKey come back as console notes the caller prints. The single-player and flood gates that were duplicated in both C functions are one C helper in front of the seam.

**Which quirks were kept, and which test covers each?** Kept: a challenge over 128 bytes gets no answer at all, but still costs flood budget because the gates run first (test a_long_challenge_is_not_answered; gate order in C); an empty challenge sets no challenge key (info_counts_public_seats_and_people); keys appear in reverse order of setting (info_answer_reads_in_reverse_order_of_setting); sv_maxclients reported as max minus private even when negative (more_private_seats_than_seats_counts_nobody); minPing/maxPing appear for any nonzero value, negative included (optional_keys_only_when_set); a forbidden character in hostname or challenge leaves that key out and prints the yellow note (a_forbidden_value_is_left_out_and_noted); an existing challenge key in serverinfo is replaced whatever its case (status_replaces_an_old_challenge_key); a full serverinfo drops the challenge with 'Info string length exceeded' (status_with_full_serverinfo_drops_the_challenge); the roster stops at the first player line that would reach MAX_MSGLEN and does not squeeze in shorter later lines (status_roster_stops_at_the_first_line_that_does_not_fit); the final datagram is still cut by NET_OutOfBandPrint's MAX_MSGLEN buffer in C. Not kept: a negative sv_privateClients made C index svs.clients[-1] (undefined); Rust counts from seat 0.

**Which C files left the product build?** No whole file leaves; SVC_Status and SVC_Info bodies in sv_main.c are compiled only under IDT3_C_BROWSER (reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 39.5 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 15.8 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 202.4 |
| checks | pass | 0 | 0.3 |
