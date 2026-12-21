# Capture the Flag (CTF) team match

Every earlier live-match oracle (`bot-match`, `bot-match-maps`,
`server-lifecycle`, `network-schedule`) runs free-for-all (`g_gametype 0`).
This oracle exercises team play and Capture the Flag (`g_gametype 4`) on
`oa_ctf2` before Phase 7.1 (server host), reusing the deterministic ledger and
fault machinery of `../bot-match/check.py` and `engine/code/server/sv_harness.c`
with no engine changes.

```sh
.venv/bin/python harness/oracles/ctf-match/check.py --negative-test
```

Measured runtime on Firefox/llvmpipe: **~4 minutes 3 seconds** (242.8 s)
including `--negative-test` (`ctf-run1` 80.5 s, `ctf-run2` 84.4 s,
`fault-entity` 51.3 s, `fault-ffa` 20.0 s, plus 14 in-process fault checks).

`tools/make-harness-pack.py` includes `oa_ctf2` (`maps/oa_ctf2.bsp`,
`maps/oa_ctf2.aas`, and its shader/texture closure) in the default minimal
harness pack alongside `aggressor` and `oa_shouse`.

## Scenario

| Field | Value |
|---|---|
| Map | `oa_ctf2` |
| Gametype | `g_gametype 4` (CTF), `sv_fps 20`, `fixedtime 50`, `sv_pure 0` |
| Seed | `1337` |
| Duration | `3,000` ticks (150 s of game time) |
| Red team (`PERS_TEAM == 1`) | Local scripted player (`c=0`, `team red`), Sarge (skill 4, `c=1`), Angelyss (skill 3, `c=3`) |
| Blue team (`PERS_TEAM == 2`) | Beret (skill 4, `c=2`), Penguin (skill 3, `c=4`), Major (skill 2, `c=5`) |

The match:

1. Plays twice with seed `1337`; both ledgers must be **identical, byte for
   byte**, and parsed console events and configstring dumps up to
   `HARNESS_MATCH_DONE` must match between runs (console parsing stops at
   `HARNESS_MATCH_DONE` so frames executed during browser teardown cannot leak
   extra dumps or announcements past tick `3,000`).
2. Asserts team assignment, flag entity state, flag carrying powerups,
   captures, returns, `CS_SCORES1`/`CS_SCORES2`/`CS_FLAGSTATUS` client
   configstring dumps (15 dumps, taken every ~200 ticks via `configstrings`),
   combat, local player usercmds, and clean console health (no `ERR_DROP`,
   `ERR_FATAL`, disconnect, timeout, or reliable overflow).
3. Compares semantic milestones (10 snapshots across base, carried, dropped,
   capture, and end-of-match states) and extracted facts against
   `golden-ctf.json` (float tolerance `1e-3`, discrete exact; no legacy C
   memory hashes).

`--baseline-dist DIR` also plays on another build and diffs the full ledger;
`--write-golden` rewrites `golden-ctf.json`; `--explore` plays once and prints
the analysis without comparing to the golden.

## What the match actually observes

Recorded from the current engine (C server host, game host, and botlib):

| Behavior | Observed in ledger / console |
|---|---|
| Team assignment (`PERS_TEAM`) | All 6 clients remain `CS_ACTIVE` on their assigned teams (`0:1, 1:1, 2:2, 3:1, 4:2, 5:2`) across all `146` settled snapshots (`tick >= 100`) |
| Flag bases at start | Both `team_CTF_redflag` (model 34, `(3576, 671, 943)`) and `team_CTF_blueflag` (model 35, `(520, 1377, 943)`) are present at their bases with `EF_NODRAW` / `SVF_NOCLIENT` clear and nonzero contents; initial `CS_FLAGSTATUS` is `"00"` |
| Flag pickup & carrying (`PW_REDFLAG`, `PW_BLUEFLAG`) | Both flags are picked up (`7` pickup announcements) and carried by opposing players only, at most one carrier per flag, and the base flag entity is hidden while away: RED flag carried across 6 spans by `c=4` (Penguin) and `c=5` (Major); BLUE flag carried by `c=3` (Angelyss, ticks `2360..2480`) |
| Dropped flags & returns | Dropped flag item entities appear when carriers are fragged (RED dropped at `(3101, 1459, 688)` at tick `900`, `CS_FLAGSTATUS` `"20"`; BLUE dropped at `(933, 709, 688)` at tick `2500`). Both return paths occur: player touch return (`Beret returned the BLUE flag!`, 1) and 30-second timeout return (`The RED flag has returned!`, 4), plus 3 carrier frags across both teams |
| Flag capture & team score | At tick `1660`, `c=5` (Major, blue) delivers the RED flag: `PERS_CAPTURES` increments `0 -> 1` as `PW_REDFLAG` clears and the RED base flag returns; console announces `Major captured the RED flag!`; client `CS_SCORES1`/`CS_SCORES2` transitions from `0/0` to `0/1` and matches per-team `PERS_CAPTURES` totals through the end of the match (15 dumps `0..14`); observed `CS_FLAGSTATUS` values cover `["00", "01", "10", "20"]` |
| Combat & scripted player | `73` total deaths across both teams with scripted local player (`c=0`, Red) emitting usercmds through tick `3000` |

## Not exercised (remains `UNKNOWN` in `docs/coverage.md`)

- **Red-team capture (`CS_SCORES1 > 0`)**: in this seed only Blue scores a
  capture (Red carries the BLUE flag, loses its carrier, and Blue returns it).
- **Capture-limit match end (`capturelimit > 0`)** and **flag-assist /
  flag-defense scoring edge cases** beyond carrier frags.
- **Other team gametypes**: Team Deathmatch (`g_gametype 3`), Tournament 1v1
  (`g_gametype 1`), Team Arena modes (1-Flag CTF, Overload, Harvester), and
  OpenArena-specific modes (Elimination, CTF Elimination, Last Man Standing,
  Double Domination, Domination).

## Negative test

`--negative-test` runs 2 real-engine fault scenarios and 14 targeted team,
flag, score, and comparator fault checks (16 checks total), verifying that each
fails for its specific reason:

| # | Fault | How | Must be caught by |
|---|---|---|---|
| 1 | Engine fault `entity` before the capture | `sv_harness.c` hook at tick `1460` (`first_cap_tick - 200`, while RED flag is carried), 1,620 ticks | Matches good run before tick `1460`, differs at/after `1460`, `tick.players` differs later |
| 2 | Real run without CTF rules (`g_gametype 0`) | Same cfg with `g_gametype 0`, 400 ticks | `teams`, `flags_at_base` |
| 3 | Client on the wrong team | Rewrite `c=2` (Beret, blue) `PERS_TEAM` to red for `tick >= 100` | `teams` |
| 4 | Carried flag powerups dropped | Zero `PW_REDFLAG` and `PW_BLUEFLAG` on all snapshots | `carry`, `flag_state` |
| 5 | Flag carried by its own team | Move `PW_REDFLAG` onto `PW_BLUEFLAG` on a blue carrier | `carry` |
| 6 | Base flag not hidden while away | Clear `EF_NODRAW` / `SVF_NOCLIENT` and set contents on flag entities | `flag_state` |
| 7 | Flag never back at its base after capture | Keep RED base flag hidden from `first_cap_tick` onward | `flag_state`, `capture` |
| 8 | Capture not credited to capturer | Zero `PERS_CAPTURES` on all players | `capture`, `events`, `scores` |
| 9 | Team score configstring stale | Rewrite `CS_SCORES2` (`7:`) to `0` in console dumps | `scores` |
| 10 | Capture announcement missing | Strip `"captured the"` lines from console log | `events`, `scores` |
| 11 | Flag returns missing | Strip `"returned the"` and `"has returned"` lines from console log | `events` |
| 12 | Flags not at base at the start | Change first `CS_FLAGSTATUS` dump from `00` to `11` | `flags_at_base` |
| 13–14 | Nondeterministic segment & tolerance boundary | Perturb one bot origin coordinate at snap `2000` by `0.01` and `0.0001` | Byte compare catches both; golden rejects `0.01` and accepts `0.0001` (`1e-3` tolerance) |
| 15–16 | Stubbed empty golden & empty ledger | Compare with `milestones=[]`; analyze `([], "")` | Both rejected (`>= 3` error tags on empty ledger) |

## When the golden changes

Same rule as `bot-match`, `bot-match-maps`, and `server-lifecycle`: live
matches are chaotic, so any change in server, game, or botlib behavior
(intended or accidental) changes the match. Explain an intended change and run
`check.py --write-golden`; the gate accepts golden updates only with
`--allow-gate-changes`.
