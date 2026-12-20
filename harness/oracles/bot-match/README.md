# Bot match: the whole simulation, live

The seeded demo plays back recorded snapshots. No server runs, no bot thinks,
nothing is predicted. This oracle plays a real match in the browser build:
the map `aggressor`, free for all, four bots of skill 2 to 5 that the server
adds, and a local player who follows a script. Client and server are split as
always: the local player is a client that talks to the server in loopback
packets, and bots live in the server.

```sh
.venv/bin/python harness/oracles/bot-match/check.py --negative-test
```

1. Plays 2,400 ticks (two minutes of game time) twice with the same seed. The
   two ledgers must be **identical, byte for byte**.
2. Checks that the match is worth comparing: everyone moves about, people die,
   bots choose long and nearby goals, several weapons are in use.
3. Compares the match with `golden.json`: players, entity counts and
   goal counts every ten seconds, fractions within 0.001. Two runs of a broken
   build agree with each other; this is what finds a change of behavior. It has
   no hashes, so how the engine stores things may change.
4. `--negative-test`: see below.

`--baseline-dist DIR` plays the match on another build too and compares the
whole ledger, hashes included. Use it to find the first tick that differs when
the golden match fails. Output: `harness/out/bot-match/*.jsonl`.

## What makes it deterministic

Simulation inputs are usercmds, packets, and time.

| Input | Pinned by |
|---|---|
| Time | The virtual clock (`harness_seed`) steps 50 ms per engine frame; `fixedtime 50` and `sv_fps 20` make that one server tick per frame |
| Order | Single thread: bots think, server tick, snapshots, client frame. Loopback packets arrive in the same frame, in order |
| Game random numbers | The game's own generator, seeded by `GAME_INIT` from the virtual clock, so from `harness_seed` |
| Botlib random numbers | Its own stream, `BotLib_Rand` in `sv_harness.c`. Before, botlib shared `rand()` with the client and renderer, so one more draw there would have changed what bots do |
| Client and engine random numbers | `rand()`, seeded at startup and at the first snapshot |
| The local player | `bot-match.cfg`, written by `check.py`: key commands and `wait`. Mouse and joystick are off |

Audit of botlib for other sources: `Sys_MilliSeconds` is on the virtual clock
already. It limits how long reachability is calculated per frame, so on the
real clock it would decide what bots know when. `time()` appears only in the
script macros `__DATE__` and `__TIME__`, `clock()` only in a debug function.

Two things that look harmless change guest memory, and with it the hashes:
one cvar more or less (guests hold cvar numbers), so every run sets the same
ones, and the graphics driver's name, which the cgame keeps. `golden.json`
depends on neither.

Two runs on one machine were compared. That the golden match is the same on
another machine is expected, because all arithmetic is Wasm's and the maths
library is linked in, but it has not been tried.

In normal play all of this is off and botlib uses `rand()` as before.

## The ledger

`engine/code/server/sv_harness.c` writes it when `harness_match` is set to a
number of ticks. One JSON object per line; everything since the last `tick`
line belongs to the next.

| `t` | What |
|---|---|
| `bot` | Which goal state belongs to which client |
| `cmd` | Each usercmd the server runs, bots included |
| `goal` | A long or nearby goal that botlib chose, or one the game pushed: area, entity, position |
| `move` | A bot changes goal area, travel type, or gets stuck |
| `weapon` | A bot changes its weapon of choice |
| `sound` | A sound the cgame starts. No name if the pack does not have it |
| `tick` | Hashes of all players and linked entities; count and hash of game traps, cgame traps, packets, submitted models; the view the cgame rendered |
| `snap` | Once a second: all players and linked entities by field, and a hash of each guest's memory |

Hashes say whether and when two runs part, the fields say how. What is not in
the ledger, and why: [docs/coverage.md](../../../docs/coverage.md), "What a
live match can record now".

## Negative test

Four matches with one fault each, injected once at tick 400. Up to there the
ledger must equal the good one. After it, a *consequence* has to show in a later
tick; the record of the fault itself does not count.

| Fault | What | Must show in |
|---|---|---|
| `goal` | One long goal is replaced by the one that was chosen before it | Players |
| `entity` | One bot gets 8 units per second of speed | Players |
| `usercmd` | One bot command turned by one degree | Players |
| `packet` | One snapshot is lost | Packets |

## When the golden match changes

The match is chaotic: one different bit early on gives another match after a
minute. So a slice that does exactly what the C code did passes, and any
other change fails, **also an intended one**. If the change is intended
(for example another number of random draws in botlib), explain it and
run `check.py --write-golden`; the gate accepts that only with
`--allow-gate-changes`.

`golden.json` was recorded from the build in which the QVM runtime, snapshot
codec, file system, collision and sound were already Rust. The server, game
host and botlib were all C, so for those it is the C behavior. The frozen all-C
build cannot play this match, because it does not have the ledger.

The golden match does not judge whether bots play *well*. For a botlib that is
meant to differ, that takes statistics over many seeds (fix-plan 8.2).
