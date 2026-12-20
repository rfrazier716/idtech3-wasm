# Attempt 2026-12-20-corpus-expansion-5-server-lifecycle-orac

- Branch: `attempt/2026-12-20-corpus-expansion-5-server-lifecycle-orac`
- Baseline: `25279693a065`
- Agent: neon-xhigh (exit 0)
- Harness: agy; provider: google; model: gemini-4-neon-xhigh; effort: xhigh
- Session: `f4439119-b9e7-4085-a4f7-4a8027f447e0`
- Agent time: 1574s
- Tokens: in 0, cache read 11,624,113, cache write ?, out 84,287
- Cost, imputed API-equivalent, not billed (subscription plans): $3.0079 (ESTIMATED from price table)
- Outcome: merged
- Finished: 2026-12-20T23:11:37+00:00

Progress (ours vs legacy C): 77.991% legacy execution eliminated vs fixed baseline (ours share 57.864%, perf ratio 0.5223); 3.344% static LOC proxy (ours 14394 + shim 3088 vs legacy 505328 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Corpus expansion 5: server lifecycle oracle (map restart/change, tick variants)

Behavior: Simulation corpus: live server lifecycle transitions (mid-match map_restart, intermission -> map change aggressor -> oa_shouse, spectator follow, kick, callvote kick) and multi-tick/non-20 sv_fps server tick variant (coverage, no substitution)

No C is retired, so 0.0% executed-instruction progress on the seeded demo. Demo-measured progress (~77.991%) exercises no server lifecycle transitions. Before Phase 7.1 (server host), map change, intermission, vote, kick, spectator follow, sv_fps != 20, and several server ticks per frame are UNKNOWN in docs/coverage.md, and map_restart is only REPEATED in qvm-traps rather than mid-fight. Validation risk of 7.1 is high without an oracle that proves server state transitions, client carry-over/drop, score resets, and residual multi-tick stepping match C. Boundary is clean: new harness/oracles/server-lifecycle/ reusing bot-match's existing sv_harness.c ledger and fault hooks with zero engine changes.

Oracle for paths the seeded demo does not exercise: harness/oracles/server-lifecycle/check.py --negative-test: plays (1) a 900-tick single-session lifecycle match (aggressor combat -> spectator follow & rejoin -> mid-match map_restart 0 -> fraglimit 2 intermission -> automatic nextmap change to oa_shouse -> direct kick -> callvote kick) and (2) a 440-tick sv_fps 30 / fixedtime 50 match (33 ms tick step, nonzero sv.timeResidual, 135 one-tick and 142 two-tick engine frames). Each plays twice (byte-identical), asserts every observable transition, and compares against semantic goldens; --negative-test verifies 3 real-engine faults plus 13 targeted lifecycle/comparator faults fail for the right reason (~2m52s).

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 77.991 (error +77.991 pts)

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for players, guests, or peers in normal play: zero engine, Rust, or binder code was modified. Under the new harness/oracles/server-lifecycle/ oracle, the gate now exercises and compares mid-match map_restart 0 (score/death reset and +450 ms settle jump with all 5 clients active), spectator follow (PMF_FOLLOW and origin tracking) and rejoin after the 5 s team-switch cooldown, fraglimit intermission (PM_INTERMISSION and readyToExit), automatic nextmap change from aggressor to oa_shouse (sv.time reset, 5 clients carried over, 5 moving bobbing platforms), direct kick, callvote kick execution via EXEC_APPEND after the 3 s vote delay, and sv_fps 30 / fixedtime 50 multi-tick server frames (33 ms tick step with alternating 1- and 2-tick frames).

**Which C structures were not carried over, and what replaced them?** None: this attempt replaces no C and adds no Rust code; it adds a corpus oracle reusing sv_harness.c and ../bot-match/check.py.

**Which quirks were kept, and which test covers each?** No quirk was changed. Observed and covered by server-lifecycle assertions and goldens: (1) SV_MapRestart_f runs 3+1 settle frames of +100 ms without zeroing sv.time, giving a +450 ms jump on the restart tick; (2) SV_SpawnServer clears sv.time and runs 4 settle frames, restarting at 450 ms and automatically carrying existing bots over when killBots is false; (3) Com_Frame calls Cbuf_Execute twice per frame (so wait 2 ~= 1 frame), and game EXEC_APPEND commands (CheckVote, ExitLevel nextmap) queue behind any remaining cfg waits, so seg1/seg2 end right before vote/intermission exit; (4) qagame enforces a 5-second team-switch cooldown and SpectatorClientEndFrame copies the followed target's playerState_t (including score/deaths) onto the spectator with PMF_FOLLOW set; (5) sv_fps 30 truncates 1000/30 to 33 ms and carries nonzero sv.timeResidual across 50 ms frames (135 one-tick, 142 two-tick frames); (6) reconnect remains UNKNOWN because CL_Disconnect_f/CL_Connect_f call SV_Shutdown / sv_killserver on a single-process listen server.

**Which C files left the product build?** none

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 1.0 |
| build | pass | 0 | 52.8 |
| smoke | pass | 0 | 14.5 |
| seeded-compare | pass | 0 | 90.1 |
| reference-compare | pass | 0 | 53.5 |
| oracles | pass | 0 | 2634.7 |
| measure-progress | pass | 0 | 86.3 |
