# Capture the Flag (CTF) team match

Every earlier live-match check (`bot-match`, `bot-match-maps`,
`server-lifecycle`, `network-schedule`) runs free-for-all (`g_gametype 0`).
This check exercises team play and Capture the Flag (`g_gametype 4`) on
`ps37ctf2` before Phase 7.1 (server host), reusing the deterministic ledger and
fault machinery of `../bot-match/check.py` and `engine/code/server/sv_harness.c`
with no engine changes.

```sh
.venv/bin/python harness/checks/ctf-match/check.py --negative-test
```

Map changed 2026-12-25 (corpus v4): `oa_ctf2` is hazard-dominated
(trigger-hurt most deaths, captures seed-luck); `ps37ctf2` captured in
16/16 scout matches across libs/bot counts with zero hazard deaths.
Duration 4,800 ticks and 3v3 bots: at 3,000 ticks / 2v3 bots red never
carried the blue flag in the product roster (scripted local player does
not play objectives).

`tools/make-harness-pack.py` includes `ps37ctf2` (`maps/ps37ctf2.bsp`,
`maps/ps37ctf2.aas`, and its shader/texture closure) in the default minimal
harness pack alongside `aggressor` and `oa_shouse`.

## Scenario

| Field | Value |
|---|---|
| Map | `ps37ctf2` |
| Gametype | `g_gametype 4` (CTF), `sv_fps 20`, `fixedtime 50`, `sv_pure 0` |
| Seed | `1337` |
| Duration | `4,800` ticks (240 s of game time) |
| Red team (`PERS_TEAM == 1`) | Local scripted player (`c=0`, `team red`), Angelyss (skill 4, `c=1`), Sarge (skill 3, `c=3`), Kyonshi (skill 2, `c=5`) |
| Blue team (`PERS_TEAM == 2`) | Beret (skill 4, `c=2`), Penguin (skill 3, `c=4`), Ayumi (skill 2, `c=6`) |

The match:

1. Plays twice with seed `1337`; both ledgers must be **identical, byte for
   byte**, and parsed console events and configstring dumps up to
   `HARNESS_MATCH_DONE` must match between runs (console parsing stops at
   `HARNESS_MATCH_DONE` so frames executed during browser teardown cannot leak
   extra dumps or announcements past tick `4,800`).
2. Asserts team assignment, flag entity state, flag carrying powerups,
   captures, returns, `CS_SCORES1`/`CS_SCORES2`/`CS_FLAGSTATUS` client
   configstring dumps (25 dumps, taken every ~200 ticks via `configstrings`),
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

Recorded from the current engine (Rust botlib product default, seed 1337
explore run 2026-12-25; golden re-recorded with corpus v4):

| Behavior | Observed in ledger / console |
|---|---|
| Team assignment (`PERS_TEAM`) | All 7 clients remain `CS_ACTIVE` on their assigned teams (`0:1, 1:1, 2:2, 3:1, 4:2, 5:1, 6:2`) across all `236` settled snapshots (`tick >= 100`) |
| Flag bases at start | Both `team_CTF_redflag` (model 34, `(1536, -1088, 24)`) and `team_CTF_blueflag` (model 35, `(-992, 864, 24)`) are present at their bases with `EF_NODRAW` / `SVF_NOCLIENT` clear and nonzero contents; initial `CS_FLAGSTATUS` is `"00"` |
| Flag pickup & carrying (`PW_REDFLAG`, `PW_BLUEFLAG`) | Both flags picked up (5 pickup announcements), carried by opposing players only, one carrier per flag, base hidden while away: RED carried in 4 spans (`c=2, c=4, c=2, c=6`); BLUE carried by `c=5` (Kyonshi, ticks `1160..1460`) |
| Dropped flags & returns | 4 carrier frags and 4 returns announced across both teams |
| Flag capture & team score | At tick `1480`, `c=5` (Kyonshi, red) delivers the BLUE flag: `PERS_CAPTURES` increments as `PW_BLUEFLAG` clears and the BLUE base returns; `CS_SCORES1`/`CS_SCORES2` ends `1/0`; observed `CS_FLAGSTATUS` values `["00", "01", "10", "21"]` |
| Combat & scripted player | `55` total deaths; scripted local player (`c=0`, Red) emitting usercmds through tick `4800` |

## Not exercised (remains `UNKNOWN` in `docs/coverage.md`)

- **Blue-team capture (`CS_SCORES2 > 0`)**: in this seed only Red scores a
  capture (Blue carries the RED flag four times without delivering).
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
| 1 | Engine fault `entity` before the capture | `sv_harness.c` hook at `first_cap_tick - 200` (while BLUE flag is carried) | Matches good run before the fault tick, differs at/after it, `tick.players` differs later |
| 2 | Real run without CTF rules (`g_gametype 0`) | Same cfg with `g_gametype 0`, 400 ticks | `teams`, `flags_at_base` |
| 3 | Client on the wrong team | Rewrite `c=2` (Beret, blue) `PERS_TEAM` to red for `tick >= 100` | `teams` |
| 4 | Carried flag powerups dropped | Zero `PW_REDFLAG` and `PW_BLUEFLAG` on all snapshots | `carry`, `flag_state` |
| 5 | Flag carried by its own team | Move `PW_REDFLAG` onto `PW_BLUEFLAG` on a blue carrier | `carry` |
| 6 | Base flag not hidden while away | Clear `EF_NODRAW` / `SVF_NOCLIENT` and set contents on flag entities | `flag_state` |
| 7 | Flag never back at its base after capture | Keep RED base flag hidden from `first_cap_tick` onward | `flag_state`, `capture` |
| 8 | Capture not credited to capturer | Zero `PERS_CAPTURES` on all players | `capture`, `events`, `scores` |
| 9 | Team score configstring stale | Rewrite the scoring team's `CS_SCORES1`/`CS_SCORES2` (`6:`/`7:`) to `0` in console dumps | `scores` |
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
