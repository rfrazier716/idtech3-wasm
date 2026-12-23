# Attempt 2026-12-23-claude-opus-a4bda8

- Branch: `attempt/2026-12-23-claude-opus-a4bda8`
- Baseline: `bd05d8b5374c`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `3c99dae8-f2f3-44be-a7f4-c93d6d25a122`
- Agent time: 495s
- Tokens: in 76, cache read 2,829,832, cache write 98,951, out 27,940
- Cost, imputed API-equivalent, not billed (subscription plans): $1.9167 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T11:09:51+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.531% static LOC proxy (ours 37895 + shim 9613 vs legacy 509406 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Map orders: what the operator's map, devmap, spmap and spdevmap mean (single player or not, cheats on or off, bots kicked, the gametype forced to single player or back to free-for-all) (SV_Map_f) answered by rust/server

Behavior: 7 server simulation host / operator console commands (map change)

The top legacy costs (huffman, COM_ParseExt, the VM interpreter) are already answered by Rust or sit inside the renderer cutover and client host, whose seams are not ready for a one-session slice; nothing in the seeded demo types a map command, so this is ~0% executed-instruction progress. Picked because the server host's operator commands are nearly all rust/server's already and SV_Map_f's command-word rules are one of the last decisions there still in C: narrow (a command word and the current gametype in, four flags out), low validation risk with a deterministic differential check, and it continues a nearly-whole system instead of opening a new one. A first pick (the banaddr/bandel argument rules in SV_ParseCIDRNotation) was dropped because it sits inside the region the merged ban-list check compiles, whose stub cannot link a new seam and which an attempt may not edit.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A server operator (or a listen-server host) typing map, devmap, spmap or spdevmap: whether cheats are allowed on the new level (sv_cheats), whether bots are dropped at spawn, whether the game becomes single player (g_gametype 2, g_doWarmup 0, sv_maxclients latched to 8) or a single-player game goes back to free-for-all. Players see cheats allowed or refused and bots kept or gone.

**Which C structures were not carried over, and what replaced them?** The C threads the decision through a mutable char* cursor into Cmd_Argv(0) (cmd += 2 after the sp prefix) and two qboolean locals set in four branches, with the gametype side effects interleaved. Rust replaces that with one pure function, server::map_order(word, running gametype) -> MapOrder { single_player, cheats, kick_bots, gametype: Option<i32> }, matching on a slice pattern for the sp prefix; C only applies the order (cvar writes, spawn). No C layout crosses the seam: a C string and an int in, four bits and the gametype out.

**Which quirks were kept, and which test covers each?** Kept: only ASCII letters fold (Q_stricmpn semantics; bytes above 127 compared raw) - unit test only_ascii_letters_fold and map-orders driver words with 0xd3/0xc1; bare 'sp' and any 'sp...' word is a single-player order that kicks bots - sp_prefix_is_single_player_and_kicks_bots, fault 2/6; spdevmap allows cheats only for exactly 'devmap' after the prefix - fault 3; devmap kicks bots - fault 4; plain map from a running single-player game forces free-for-all, even devmap - leaving_single_player_goes_back_to_free_for_all, fault 5/7; cvar write order (gametype, warmup, latched seats) unchanged - driver logs compared byte for byte, fault 8.

**Which C files left the product build?** None. SV_Map_f's command-word branches no longer run in the product (reference kept under IDT3_C_MAPORDER), but sv_ccmds.c stays linked for the other operator commands.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 136.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 28.1 |
| artifact-guardrails | pass | 0 | 0.6 |
| corpus | pass | 0 | 223.7 |
| checks | pass | 0 | 21.2 |
