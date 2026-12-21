# Attempt 2026-12-20-rescue-corpus-expansion-6-ctf-previous-a

- Branch: `attempt/2026-12-20-rescue-corpus-expansion-6-ctf-previous-a`
- Baseline: `69f8d744520a`
- Agent: neon-xhigh (exit 0)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Session: `168a09cd-42a4-4c41-852f-b86b05a8e54b`
- Agent time: 1089s
- Tokens: in 0, cache read 4,399,220, cache write ?, out 41,009
- Cost, imputed API-equivalent, not billed (subscription plans): $1.2750 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-21T00:48:02+00:00

Progress (ours vs legacy C): 77.991% legacy execution eliminated vs fixed baseline (ours share 57.87%, perf ratio 0.5224); 3.344% static LOC proxy (ours 14394 + shim 3088 vs legacy 505328 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Rescue corpus expansion 6: CTF pack default and team-match oracle

Behavior: Simulation corpus: server/game QVM team play (CTF, g_gametype 4) on oa_ctf2 with bots on both teams and a scripted local player — team assignment, flag bases, flag pickup/carry/capture/return, and team scores (coverage, no substitution)

No C is retired, so 0.0% executed-instruction progress on the seeded demo; hot demo functions (huffman increment, COM_ParseExt, VM_CallInterpreted) are unaffected. Before Phase 7 (server host / game host substitution), team gametypes and CTF remain UNKNOWN in docs/coverage.md: every merged live-match oracle runs FFA (g_gametype 0), leaving team assignment (PERS_TEAM), CTF flag entity state, flag powerups (PW_REDFLAG/PW_BLUEFLAG), capture/return scoring (PERS_CAPTURES), and CS_SCORES1/2 / CS_FLAGSTATUS configstrings with no recorded C reference. Validation risk of 7.1 is high without team-mode coverage. Boundary is clean: salvage attempt/2026-12-20-corpus-expansion-6-ctf-pack-default-and-claude-opus-5b5910 (tools/make-harness-pack.py default map + harness/oracles/ctf-match/check.py + golden-ctf.json, zero engine changes), add missing oracle.json and README.md, fix console teardown race at HARNESS_MATCH_DONE, verify determinism and negative tests, and update docs.

Oracle for paths the seeded demo does not exercise: harness/oracles/ctf-match/check.py --negative-test: plays a seeded 3,000-tick CTF match on oa_ctf2 (g_gametype 4, 5 bots on red/blue + scripted local player on red) twice with byte-identical ledgers and identical console events/dumps up to HARNESS_MATCH_DONE; asserts PERS_TEAM assignment, both flags at base initially (entities + CS_FLAGSTATUS), PW_REDFLAG/PW_BLUEFLAG carrying invariants, pickup/capture/return console announcements, CS_SCORES1/2 matching announced captures and final per-team PERS_CAPTURES sums, and semantic golden milestones; --negative-test verifies 2 real engine faults (sv_harness.c entity fault + FFA g_gametype 0 run) and 14 targeted team/flag/score/comparator fault checks (16 total) each fail for the right reason (242.8s).

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 77.991 (error +77.991 pts)

## Review questions

**What can a player, guest, or peer observe?** No behavior changes for players, guests, or peers in normal play: zero engine, Rust, or binder code was modified. tools/make-harness-pack.py now includes oa_ctf2 (maps/oa_ctf2.bsp, maps/oa_ctf2.aas, and its dependency closure) in the default minimal harness pack (~28.3 MB, matching the already-rebuilt dist/baseoa/harness.pk3). Under the new harness/oracles/ctf-match/ oracle, the gate now exercises and compares a 3,000-tick g_gametype 4 CTF team match on oa_ctf2 with 5 bots across Red/Blue and a scripted local player on Red: PERS_TEAM assignment, flag bases, carried PW_REDFLAG/PW_BLUEFLAG, dropped flag entities, carrier frags, player touch and 30-second timeout returns, capture scoring (PERS_CAPTURES), client CS_SCORES1/CS_SCORES2 and CS_FLAGSTATUS configstring dumps, byte-identical ledger and console determinism across runs, semantic golden milestones, and 16 injected fault checks.

**Which C structures were not carried over, and what replaced them?** None: this attempt replaces no C and adds no Rust code; it salvages and completes the CTF corpus oracle and default harness-pack map entry reusing sv_harness.c and ../bot-match/check.py.

**Which quirks were kept, and which test covers each?** No quirk was changed. Observed and covered by ctf-match assertions and golden-ctf.json: (1) base flag entities (team_CTF_redflag model 34, team_CTF_blueflag model 35) remain at their spawn coordinates and toggle EF_NODRAW, SVF_NOCLIENT, and contents == 0 while carried or dropped, while a dropped flag spawns as a separate item entity; (2) PERS_TEAM stays settled for all 6 clients after team red runs (local player joins as spectator before team red), and PW_REDFLAG/PW_BLUEFLAG are mutually exclusive with the opposite team and dropped state; (3) CS_FLAGSTATUS encodes two-character status (00/01/10/20) and CS_SCORES1/CS_SCORES2 match announced captures and per-team PERS_CAPTURES sums; (4) parse_console() stops at HARNESS_MATCH_DONE so frames executed during browser teardown cannot leak post-tick-3000 configstrings dumps (fixing a teardown race where CTF_DUMP 15 sporadically appeared past tick 3,000).

**Which C files left the product build?** none

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.9 |
| build | pass | 0 | 34.7 |
| smoke | pass | 0 | 13.7 |
| seeded-compare | pass | 0 | 73.0 |
| reference-compare | pass | 0 | 37.3 |
| oracles | pass | 0 | 2319.5 |
| measure-progress | pass | 0 | 84.8 |
