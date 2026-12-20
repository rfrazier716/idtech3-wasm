# Bot matches on other maps, seeds and skills

`bot-match` plays one match: `aggressor`, seed 1337, four bots of skill 2 to 5.
This oracle plays two more, with the same machinery (it loads
`../bot-match/check.py`: script, ledger, fault hooks, comparisons), so read
that README for how a match is made deterministic and what the ledger holds.

```sh
.venv/bin/python harness/oracles/bot-match-maps/check.py --negative-test
```

| Match | Map | Seed | Bots (skill) | Ticks |
|---|---|---|---|---|
| `shouse` | `oa_shouse`: lava pit, bobbing platforms, jump pads | 1337 | Kyonshi 1, Grism 2, Major 4, Tanisha 5 | 1,200 |
| `aggressor-4242` | `aggressor` | 4242 | Angelyss 1, Beret 5, Sarge 1, Penguin 5 | 1,200 |

Both include the scripted local player. Each match:

1. Is played twice with its seed; the ledgers must be **identical, byte for
   byte**.
2. Must be worth comparing: `bot-match`'s coverage checks (everyone moves,
   at least 3 deaths, long and nearby goals, 3 weapons, ...), plus an
   obituary printed by the cgame; on `oa_shouse` also a platform that moves
   and a death in lava.
3. Is compared with `golden-<match>.json` (players, entity counts, goal
   counts every ten seconds, fractions within 0.001).

`--baseline-dist DIR` also plays each match on another build and compares the
whole ledger. `--only NAME` plays one match. Run time on this VM: about 4
minutes with `--negative-test` (a 1,200-tick match takes 35 to 50 seconds).

## What the matches actually exercised

Measured when the goldens were recorded (C server, game and botlib):

| | `shouse` | `aggressor-4242` |
|---|---|---|
| Deaths (persistant) = obituaries | 17: 13 frags, 4 lava | 11 frags |
| Goals long / nearby | 62 / 44 | 95 / 94 |
| Travel types | walk, walk off ledge | walk, walk off ledge |
| Weapons held | 6 | 8 |
| Movers that move | 5 (the bobbing platforms) | none on the map |

Not observed, so not claimed: **all four lava deaths are the scripted local
player** (no bot entered the lava); in the once-a-second snapshots **nobody
stands on a platform** (`ground` is never a mover), and bots never chose
jump pad or `func_bobbing` travel. Lava damage, and platform motion as an
entity, are covered; riding a platform is not.

Obituaries come from the console (`CG_Obituary`), because the ledger does not
keep the means of death (`eventParm`) and samples entities once a second.

## Negative test

| Fault | How | Must |
|---|---|---|
| Engine fault `goal` on `oa_shouse` | `sv_harness.c` hook, tick 400 | Differ first at or after tick 400, players differ later |
| Engine fault `entity` on `oa_shouse` | Same | Same |
| Wrong seed | `aggressor` with 4243, 400 ticks, against the 4242 golden | Differ from the golden |
| Wrong map | The `oa_shouse` match against the `aggressor-4242` golden, milestones only | Differ (not only by name) |
| Ledger tampered by 0.01 | One bot coordinate in a golden snapshot | Fail the byte compare and the golden |
| Ledger tampered by 0.0001 | Same | Fail the byte compare, **pass** the golden (the tolerance is 0.001) |
| Frozen bots | Every bot kept at its first position | Fail coverage ("moves about") |
| Match cut to 2 seconds | Ledger after tick 40 removed | Fail coverage (deaths, obituary) |

## When a golden changes

As for `bot-match`: a match is chaotic, so any change of behavior (intended
or not) changes it. Explain an intended one and run `check.py --write-golden`;
the gate accepts that only with `--allow-gate-changes`.

## Team modes

Not here. The harness pack (`tools/make-harness-pack.py`) has `aggressor`
and `oa_shouse` only. OpenArena has CTF maps with `.aas` files (`oa_ctf2.bsp`
in `pak1-maps.pk3`, its `.aas` in `pak6-misc.pk3`), but the gate does not
build the pack: it copies the `harness.pk3` that is already in `dist/` into
both the baseline and candidate trees. An oracle that needs a new map would
fail on any machine whose pack predates it, and growing the shared pack
changes what every other oracle loads. That is an operator step (rebuild the
pack everywhere, then add the match), see `docs/coverage.md`.
