# Server lifecycle: restart, map change, intermission, kick, vote, spectator follow, tick variants

`bot-match` and `bot-match-maps` play uninterrupted single-map matches at
`sv_fps 20` with one server tick per engine frame (`fixedtime 50`). This oracle
exercises server lifecycle transitions and multi-tick stepping before Phase 7.1
(server host), reusing the ledger and fault machinery of
`../bot-match/check.py` and `engine/code/server/sv_harness.c` with no engine
changes.

```sh
.venv/bin/python harness/oracles/server-lifecycle/check.py --negative-test
```

Measured runtime on Firefox/llvmpipe: **~2 minutes 52 seconds** (172 s)
including `--negative-test` (`lifecycle` ~35 s/run, `tick30` ~17 s/run, plus
3 short real-engine fault runs ~66 s total and 13 in-process fault checks).

## Scenarios

| Scenario | Maps | Seed | Ticks | `sv_fps` / `fixedtime` | What it exercises |
|---|---|---|---|---|---|
| `lifecycle` | `aggressor` -> `oa_shouse` | 1337 | 900 | `20` / `50` (50 ms) | Combat -> spectator follow (`team spectator` + `follow 4`) & rejoin (`team free`) -> mid-match `map_restart 0` -> combat to `fraglimit 2` -> `PM_INTERMISSION` -> `+attack` ready -> automatic `nextmap` change to `oa_shouse` -> direct `kick Angelyss` -> `callvote kick Beret` |
| `tick30` | `aggressor` | 1337 | 440 | `30` / `50` (33 ms) | `sv_fps != 20` (`1000 / 30 = 33` ms integer truncation), nonzero `sv.timeResidual` carry-over across frames, alternating 1- and 2-tick `SV_Frame` loops |

Both scenarios run with 4 bots (`Angelyss 2`, `Beret 3`, `Sarge 4`, `Penguin 5`)
plus the scripted local player. Each scenario:

1. Plays twice with seed 1337; both ledgers must be **identical, byte for
   byte**.
2. Asserts every observable transition from the ledger and console (no
   `ERR_DROP`, `ERR_FATAL`, disconnect, timeout, or reliable overflow).
3. Compares semantic milestones and transition timings against
   `golden-lifecycle.json` and `golden-tick30.json` (no legacy C memory hashes;
   float tolerance `1e-3`, discrete exact).

`--only lifecycle|tick30` runs one scenario; `--baseline-dist DIR` also plays
on another build and diffs the full ledger; `--write-golden` rewrites the
goldens.

## What the scenarios actually observe

Recorded from the current engine (C server host, game host, and botlib):

### `lifecycle` (900 ticks, `aggressor` -> `oa_shouse`)

| Phase | Observed in ledger / console |
|---|---|
| Pre-restart combat (`aggressor`) | All 5 clients active (`state == 4`); max scores = 3, deaths = 4 before restart (excluding follower copy) |
| Spectator follow & rejoin | Snaps 220..320 (6 snaps, 6 distinct positions): local player `c=0` has `PMF_FOLLOW` (`pmFlags & 4096 != 0`) and `origin == bot 4 origin` within `1e-3`. After the game's 5-second team-switch cooldown, `team free` rejoins active play at snap 340 (`PMF_FOLLOW == 0`, `PERS_TEAM == 0`) |
| Mid-match `map_restart 0` | Tick 347: `sv.time` jumps `17700 -> 18150` ms (`+450` ms = 4 settle frames of `+100` ms in `SV_MapRestart_f` + `50` ms tick). Snap 340 scores/deaths `2/4` -> snap 360 `0/0`; all 5 clients remain `CS_ACTIVE` |
| Post-restart combat & intermission | `fraglimit 2` hit (`Penguin^7 hit the fraglimit.`); snaps 580..660 (5 snaps): all 5 players at `pmType == 5` (`PM_INTERMISSION`). `+attack` latches `readyToExit` (`STAT_CLIENTS_READY` bit 0) |
| Map change (`aggressor` -> `oa_shouse`) | Tick 667: `ExitLevel()` runs `vstr nextmap` (`map oa_shouse; exec seg2.cfg`), resetting `sv.time` `34100 -> 450` ms. Console logs `Server: aggressor` then `Server: oa_shouse`. All 5 clients carry over without disconnect, scores/deaths reset to `0/0`, 5 moving `ET_MOVER` platforms appear (`[74, 75, 95, 96, 97]`, vs 0 on `aggressor`), combat resumes (scores = 2, deaths = 2) |
| Direct `kick` | `kick Angelyss` (`c=1`): console logs `Angelyss^7 was kicked`, last `cmd` at tick 770, absent from snapshots from tick 780 onward (5 -> 4 clients), never reappears |
| `callvote kick` | `callvote kick Beret` (`c=2`) at the end of `seg2.cfg` (so `cmd_text` is empty when `CheckVote` appends `clientkick 2` after the 3 s vote delay): console logs `called a vote.`, `Vote passed.`, `Beret^7 was kicked`; last `cmd` at tick 862, absent from snapshots from tick 880 onward (4 -> 3 clients); surviving clients `[0, 3, 4]` stay active and emit `cmd`s through tick 900 |

### `tick30` (440 ticks, `aggressor`, `sv_fps 30`, `fixedtime 50`)

- Every tick-to-tick `sv.time` delta is `33` ms (`{33: 439}`), exercising
  `sv_fps != 20` and integer division `1000 / 30`.
- Grouping ticks after tick 20 by engine frame boundary (a new `Com_Frame`
  begins when `scenes > 0` or `cgameTraps[0] > 0`; a second tick inside the
  same `SV_Frame` loop has both `== 0`) yields alternating 1-tick and 2-tick
  frames (`135` one-tick frames and `142` two-tick frames, `142` in-frame
  second ticks), exercising `sv.timeResidual` carry-over and multi-tick
  `GAME_RUN_FRAME` execution.
- Combat is active (scores = 4, deaths = 4, 23 long and 19 nearby bot goals).

## Not exercised (remains `UNKNOWN` in `docs/coverage.md`)

- **Reconnect** (`disconnect` + `connect` / `reconnect`): in a single-process
  listen server, `CL_Disconnect_f` raises `ERR_DISCONNECT` -> `SV_Shutdown`,
  and `CL_Connect_f` sets `sv_killserver 1`, shutting down the server itself.
  Testing disconnect/reconnect requires a separate server process and remote
  client.
- **Failed/rejected votes** and **multi-human vote tallies**: only one human
  client is present, so calling a vote immediately passes (`1 > 1/2`).
- **Delayed `map_restart <seconds>`** (`sv.restartTime` countdown), **server
  time wrap** (`svs.time > 0x70000000`), **dedicated server**, and **several
  remote clients**.

## Negative test

`--negative-test` runs 3 real-engine fault scenarios and 13 targeted lifecycle
and comparator faults, checking that each fails for its specific reason:

| Fault | How | Must be caught by |
|---|---|---|
| Engine fault `entity` after map change | `sv_harness.c` hook at tick `map_change_tick + 40` (707) on `oa_shouse`, 787 ticks | Matches good run before tick 707, differs at/after 707, `tick.players` differs later |
| Engine fault `entity` at `sv_fps 30` | `sv_harness.c` hook at tick 200 on `tick30`, 320 ticks | Matches good run before tick 200, differs at/after 200, `tick.players` differs later |
| `map_restart` omitted (real run) | `seg1.cfg` without `map_restart 0`, 400 ticks | `map_restart_jump` |
| Restart scores/deaths not reset | Keep `+450` ms jump, restore pre-restart scores/deaths at snap 360 | `map_restart_reset` |
| Map change missing `oa_shouse` movers | Strip `ET_MOVER` entities after map change | `map_change_state` and golden mismatch |
| Spectator follow broken | Clear `PMF_FOLLOW` bit on local player | `spectator_follow` |
| Intermission missing | Replace `PM_INTERMISSION` with `PM_NORMAL` | `intermission` |
| Direct kick ignored | Keep client 1 in post-kick snapshots | `direct_kick` |
| Vote kick ignored | Keep client 2 in post-vote-kick snapshots | `vote_kick` |
| `tick30` wrong `sv_fps` (`dt = 50`) | Rewrite tick times to 50 ms step | `tick_dt` |
| `tick30` single tick per frame | Set `scenes = 1` and `cgameTraps > 0` on every tick | `multi_tick` |
| Nondeterministic `oa_shouse` segment (`0.01` / `0.0001`) | Perturb one bot coordinate at snap 760 | Byte compare catches both; golden rejects `0.01` and accepts `0.0001` (`1e-3` tolerance) |
| Stubbed empty golden & empty ledger | Compare with `milestones=[]`; validate `[]` | Both rejected |

## When goldens change

Same rule as `bot-match` and `bot-match-maps`: live matches are chaotic, so any
change in server/game/botlib behavior (intended or accidental) changes the
match. Explain an intended change and run `check.py --write-golden`; the gate
accepts golden updates only with `--allow-gate-changes`.
