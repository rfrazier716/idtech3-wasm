# Attempt 2026-12-23-rescue-2026-12-23-claude-sonnet-c6288e-a

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-sonnet-c6288e-a`
- Baseline: `e0370378c929`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `06a562b8-7371-414a-8714-5741b32c78cc`
- Agent time: 578s
- Tokens: in 82, cache read 2,955,905, cache write 93,993, out 28,799
- Cost, imputed API-equivalent, not billed (subscription plans): $1.9194 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T08:58:52+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.241% static LOC proxy (ours 36695 + shim 9007 vs legacy 508858 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Status table: what a server operator's status command prints -- the map line, the column heads, and per seat the score, ping or CON/ZMB, the name padded by its visible letters, the address and the rate (SV_Status_f) answered by rust/server

Behavior: 7 server simulation host / operator console: status table

Rescue of c6288e, which died before picking anything (empty logs, no commits). The natural follow-on, the download block window, is blocked: the merged download-requests check reads the window counters straight out of client_t, so moving them to Rust needs an operator-approved gate change (noted in the commit). 7.1 Server host stays the system in progress; the top-cost legacy entries (huffman, COM_ParseExt, the VM interpreter) are already Rust, so cost is ~0% here (status runs on an operator command). The status table is an unowned piece with a clean boundary: per seat a few plain values in, one line of text out; low validation risk because the C body stays as the reference and is compared on generated rows (color codes, long names, long addresses, huge pings and scores).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** An operator (server console or rcon) typing status sees the map line, the column heads and one line per occupied seat: seat, score, ping or CON/ZMB, name, address, rate. Text is byte-identical to C. Only difference: rcon redirect packets may now split at whole-line instead of per-field boundaries, since each line is printed with one Com_Printf; the concatenated text is unchanged.

**Which C structures were not carried over, and what replaced them?** SV_Strlen and the per-field Com_Printf ladder with its two do/while blank loops and the 16/39 magic column arithmetic are gone from the product. Rust has a Presence enum (Connecting/Leaving/Playing{ping}) instead of reading clientState_t, a Sitting value of plain fields instead of client_t/playerState_t, one padded() rule for both columns and named column constants; C only finds the occupied seats and prints the returned line.

**Which quirks were kept, and which test covers each?** Kept: at least one blank after the name and the address however long they are (unit test long_names_and_addresses_keep_one_blank, check generates 21+ letter names and 47-byte IPv6 addresses); color codes are ^ + ASCII letter/digit only, so a lone ^, ^^, ^- and ^ + high byte take room (color_codes_take_no_room_but_a_lone_caret_does, check generates them); pings capped at 9999 but scores/seats/rates never cut, so wide numbers push the line right (pings_are_capped_and_numbers_never_cut, check uses INT_MIN/INT_MAX edges); primed seats show a ping like active ones; ^7 before the address; the trailing blank line. status-table check: 45083 lines, 0 differences; do-nothing library and 8/8 faults caught.

**Which C files left the product build?** No whole file. SV_Strlen and the C body of SV_Status_f in sv_ccmds.c are compiled only under IDT3_C_STATUS (reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 94.0 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 28.4 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 224.4 |
| checks | pass | 0 | 8.0 |
