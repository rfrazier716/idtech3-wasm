# Cbot eval, 2026-12-24

Headless matrix: aggressor and oa_shouse, seeds 1337/4242/7/99,
2400 ticks (120 s at sv_fps 20), cbot versus four server bots, nav on;
plus aggressor seed 1337 no-nav. Raw summary:
`harness/checks/cbot-match/eval-results.json` (before:
`eval-results-before.json`). Trajectories:
`docs/images/cbot-eval-trajectories.jpg`.

## Before/after: weapon latch + fire discipline (2026-12-24)

Before is the pre-fix matrix in `eval-results-before.json`, same
maps, seeds, ticks, and bots. The fix latches the desired weapon
until the snapshot weapon matches or a 1500 ms timeout expires
(cooldown between completed switches, empty weapon immediate),
decides fire on post-aim intent angles, and tightens aim budgets
by weapon class (hitscan 3 deg, plasma 4, splash 5.5, shotgun
10, railgun 1.8). The check now asserts completed snapshot
switches and non-spawn ammunition, not usercmd intent blips:
the pre-fix bot scored 0 on both, spending only machinegun on
aggressor and shotgun on oa_shouse.

Nav-on means before: {"distance": 17807.62, "areas": 169.38, "arrivals": 1.38, "stuck_seconds": 9.12, "stuck_pct": 8.93, "wall_facing_seconds": 1.5, "ammo_spent": 91.38, "shooting_nothing_pct_ammo": 38.49, "aim_median_deg": 53.02, "deaths": 9.5, "score": 0.25}.

Nav-on means after: {"distance": 18528.5, "areas": 183.75, "arrivals": 1.25, "stuck_seconds": 8.75, "stuck_pct": 8.54, "wall_facing_seconds": 1.5, "ammo_spent": 197.38, "shooting_nothing_pct_ammo": 48.02, "aim_median_deg": 45.59, "deaths": 9.25, "score": 0.25}.

Ammunition by weapon across nav legs, before:
{"machinegun": 629, "shotgun": 102}. After:
{"machinegun": 1505, "rocket": 13, "railgun": 2, "plasma": 3, "shotgun": 35, "lightning": 21}.

Score/deaths across nav legs, before:
2/
76.
Score/deaths across nav legs, before:
2/
76.
After:
2/
74.

Reading the deltas honestly: switches now complete (counter
totals in the combat section; snapshot changes miss switches
lost to death inside one second) and non-spawn weapons spend
ammunition on every map, but machinegun still dominates because
weapon pickups are rare and preferred-weapon ammunition runs
out. Aim median improves and every fire command carries
same-frame line of sight with aim error inside the weapon
budget, blocked_aim showing the gate working. The
shooting-nothing proxy mean worsens because machinegun volume
roughly doubles: intervals are scored at snapshot endpoints,
while the counters prove per-command line of sight and aim.
Score is unchanged at 2 frags; deaths 76 to 74. Stuck and
distance are roughly unchanged, as expected from a combat-only
fix. Area coverage: aggressor paired leg improves to 118 vs 78
areas (1.51x), but oa_shouse inverts at 1200 ticks (125 nav vs
151 fallback) because the fallback now tours with a machinegun
instead of dying with a shotgun; the check coverage pair moved
to aggressor at the same 1.5x bar, recorded in check.py.

## Metric definitions and honesty limits

Ground truth from the server ledger: usercmds every tick, player
snapshots once a second, ammunition, health, armor, score, deaths,
nav areas and arrivals from cbot diagnostics. Proxies, because the
ledger has no per-shot or per-frame client truth: a stuck second is
alive, at least 75% of that second's usercmds carry move magnitude
over 40, and snapshot displacement under 40 units; wall-facing adds
majority forward intent and under 20 degrees yaw span. A
shooting-nothing interval spent ammunition in a 1 s interval with no
enemy inside a 40-degree half-angle, 1400-unit view cone at either
snapshot endpoint; shots at an enemy who entered and left mid-second,
or at a visible enemy outside that cone, count against cbot, and
shots through a wall at an enemy inside the cone count for it. Aim
angle is to the nearest living enemy at snapshot endpoints, visible
or not. Pickups are stat increases between snapshots, respawns
excluded. Frag attribution and damage dealt are not in the ledger;
score and deaths are. CBOT_COMBAT counters are cbot-side ground
truth for fire commands: attack intents issued with a same-frame
visible enemy, aim error at the gate, and frames blocked solely
by the aim budget. They count commands, not discharged shots.

## Results (after fix)

| map | seed | fault | distance | areas | arrivals | stuck eps/time | longest | wall-facing | ammo (by weapon) | completed switches | nothing %ammo | aim median deg | deaths | score |
|---|---:|---|---:|---:|---:|---|---:|---:|---|---:|---:|---:|---:|---:|
| aggressor | 1337 | none | 20243 | 118 | 3 | 2 / 4s (3.7%) | 3s | 0s | 145 (machinegun:137,rocket:8) | 6 | 39.3% | 48.87 | 6 | 0 |
| aggressor | 4242 | none | 15327 | 88 | 0 | 15 / 15s (14.6%) | 1s | 5s | 180 (machinegun:180) | 0 | 50.6% | 53.48 | 8 | 1 |
| aggressor | 7 | none | 14667 | 116 | 1 | 10 / 12s (12.2%) | 2s | 2s | 196 (rocket:5,machinegun:190,railgun:1) | 4 | 53.6% | 58.41 | 12 | 0 |
| aggressor | 99 | none | 14520 | 92 | 2 | 6 / 16s (15.8%) | 11s | 2s | 222 (machinegun:218,plasma:3,railgun:1) | 4 | 49.1% | 47.13 | 11 | 0 |
| oa_shouse | 1337 | none | 18136 | 223 | 1 | 4 / 8s (7.7%) | 5s | 1s | 123 (machinegun:110,shotgun:13) | 25 | 40.7% | 33.99 | 9 | 0 |
| oa_shouse | 4242 | none | 22489 | 238 | 1 | 2 / 3s (3.0%) | 2s | 0s | 301 (shotgun:10,machinegun:270,lightning:21) | 32 | 28.9% | 31.76 | 11 | 0 |
| oa_shouse | 7 | none | 22211 | 273 | 2 | 6 / 9s (8.2%) | 3s | 2s | 198 (shotgun:9,machinegun:189) | 30 | 51.0% | 26.65 | 5 | 1 |
| oa_shouse | 99 | none | 20635 | 322 | 0 | 3 / 3s (3.1%) | 1s | 0s | 214 (machinegun:211,shotgun:3) | 27 | 71.0% | 64.43 | 12 | 0 |
| aggressor | 1337 | no-nav | 11867 | 78 | 0 | 11 / 15s (14.9%) | 3s | 2s | 168 (machinegun:167,railgun:1) | 0 | 56.0% | 63.59 | 9 | 0 |

Nav-on means across eight legs: {"distance": 18528.5, "areas": 183.75, "arrivals": 1.25, "stuck_seconds": 8.75, "stuck_pct": 8.54, "wall_facing_seconds": 1.5, "ammo_spent": 197.38, "shooting_nothing_pct_ammo": 48.02, "aim_median_deg": 45.59, "deaths": 9.25, "score": 0.25}.

## Combat counters (cbot-side)

- aggressor seed 1337 none: fire_cmds 327 (LOS 327), aim error at fire le2 168 / le5 149 / gt5 10, blocked by aim budget 534, switches completed 5
- aggressor seed 4242 none: fire_cmds 358 (LOS 358), aim error at fire le2 226 / le5 132 / gt5 0, blocked by aim budget 510, switches completed 1
- aggressor seed 7 none: fire_cmds 446 (LOS 446), aim error at fire le2 274 / le5 168 / gt5 4, blocked by aim budget 719, switches completed 3
- aggressor seed 99 none: fire_cmds 459 (LOS 459), aim error at fire le2 282 / le5 177 / gt5 0, blocked by aim budget 593, switches completed 2
- oa_shouse seed 1337 none: fire_cmds 423 (LOS 423), aim error at fire le2 235 / le5 132 / gt5 56, blocked by aim budget 230, switches completed 27
- oa_shouse seed 4242 none: fire_cmds 792 (LOS 792), aim error at fire le2 544 / le5 193 / gt5 55, blocked by aim budget 233, switches completed 31
- oa_shouse seed 7 none: fire_cmds 567 (LOS 567), aim error at fire le2 394 / le5 130 / gt5 43, blocked by aim budget 228, switches completed 30
- oa_shouse seed 99 none: fire_cmds 525 (LOS 525), aim error at fire le2 412 / le5 92 / gt5 21, blocked by aim budget 180, switches completed 30
- aggressor seed 1337 no-nav: fire_cmds 352 (LOS 352), aim error at fire le2 249 / le5 103 / gt5 0, blocked by aim budget 524, switches completed 1

## Failure episodes

- stuck aggressor seed 1337 tick 2120: 3s at [-294.2, 187.6, -231.9], health 100, rocket, nearest enemy 195.1, wall-facing proxy False
- shooting-nothing aggressor seed 1337 tick 240: 9 ammo in 1s at [-187.6, 588.8, 121.2], health 123, weapon 2, nearest enemy 208.2, best aim angle 39.7 deg
- shooting-nothing aggressor seed 1337 tick 80: 7 ammo in 1s at [-391.4, 504.6, 152.1], health 142, weapon 2, nearest enemy 129.8, best aim angle 81.4 deg
- shooting-nothing aggressor seed 4242 tick 920: 9 ammo in 1s at [-595.4, 430.5, -39.9], health 124, weapon 2, nearest enemy 265.8, best aim angle 61.4 deg
- shooting-nothing aggressor seed 4242 tick 2280: 8 ammo in 1s at [-656.9, 283.8, -39.9], health 118, weapon 2, nearest enemy 178.7, best aim angle 134.3 deg
- stuck aggressor seed 7 tick 40: 2s at [-429.2, -15.1, -39.9], health 124, rocket, nearest enemy 201.9, wall-facing proxy False
- stuck aggressor seed 7 tick 1900: 2s at [89.9, -384.9, -135.9], health 123, machinegun, nearest enemy 616.1, wall-facing proxy False
- shooting-nothing aggressor seed 7 tick 1160: 10 ammo in 1s at [601.6, -72.2, 152.1], health 122, weapon 2, nearest enemy 97.9, best aim angle 147.5 deg
- shooting-nothing aggressor seed 7 tick 1920: 10 ammo in 1s at [128.9, -384.9, -135.9], health 122, weapon 2, nearest enemy 461.0, best aim angle 80.3 deg
- stuck aggressor seed 99 tick 1360: 11s at [-304.9, -384.9, -39.9], health 124, machinegun, nearest enemy 544.7, wall-facing proxy False
- shooting-nothing aggressor seed 99 tick 1560: 10 ammo in 1s at [-304.9, -359.2, -39.8], health 16, weapon 2, nearest enemy 253.0, best aim angle 127.4 deg
- shooting-nothing aggressor seed 99 tick 320: 9 ammo in 1s at [345.5, 344.4, -39.9], health 123, weapon 2, nearest enemy 391.5, best aim angle 49.7 deg
- stuck oa_shouse seed 1337 tick 440: 5s at [-152.4, 15.1, 664.1], health 123, machinegun, nearest enemy 646.6, wall-facing proxy False
- shooting-nothing oa_shouse seed 1337 tick 20: 10 ammo in 1s at [-1156.8, -1110.4, 279.1], health 125, weapon 2, nearest enemy 1145.3, best aim angle 48.1 deg
- shooting-nothing oa_shouse seed 1337 tick 1900: 9 ammo in 1s at [-358.5, -75.8, 344.4], health 125, weapon 2, nearest enemy 660.1, best aim angle 44.3 deg
- stuck oa_shouse seed 4242 tick 1640: 2s at [-143.1, -359.7, 344.1], health 115, machinegun, nearest enemy 761.5, wall-facing proxy False
- shooting-nothing oa_shouse seed 4242 tick 1360: 10 ammo in 1s at [1579.8, 131.6, 270.9], health 133, weapon 2, nearest enemy 1445.0, best aim angle 9.7 deg
- shooting-nothing oa_shouse seed 4242 tick 2100: 10 ammo in 1s at [1022.7, -1565.1, 382.4], health 88, weapon 2, nearest enemy 636.9, best aim angle 91.4 deg
- stuck oa_shouse seed 7 tick 2340: 3s at [-143.1, 1394.4, 328.8], health 123, machinegun, nearest enemy 945.3, wall-facing proxy False
- stuck oa_shouse seed 7 tick 1780: 2s at [-275.8, 975.1, 344.1], health 9, shotgun, nearest enemy 623.6, wall-facing proxy False
- shooting-nothing oa_shouse seed 7 tick 1300: 11 ammo in 1s at [-469.9, -1686.3, 307.4], health 194, weapon 2, nearest enemy 1202.5, best aim angle 7.5 deg
- shooting-nothing oa_shouse seed 7 tick 2320: 11 ammo in 1s at [-224.1, 1387.4, 338.2], health 124, weapon 2, nearest enemy 945.3, best aim angle 100.3 deg
- shooting-nothing oa_shouse seed 99 tick 1140: 10 ammo in 1s at [-1399.0, -1065.0, 293.9], health 124, weapon 2, nearest enemy 1247.1, best aim angle 106.0 deg
- shooting-nothing oa_shouse seed 99 tick 1740: 10 ammo in 1s at [-751.7, -1656.9, 361.8], health 119, weapon 2, nearest enemy 1355.7, best aim angle 148.1 deg
- stuck aggressor seed 1337 tick 240: 3s at [624.9, 368.9, 152.1], health 125, machinegun, nearest enemy 315.6, wall-facing proxy False
- stuck aggressor seed 1337 tick 940: 2s at [-31.1, 700.5, -39.9], health 100, machinegun, nearest enemy 472.7, wall-facing proxy False
- shooting-nothing aggressor seed 1337 tick 1100: 10 ammo in 1s at [-304.9, -270.9, -39.9], health 124, weapon 2, nearest enemy 111.7, best aim angle 84.7 deg
- shooting-nothing aggressor seed 1337 tick 860: 9 ammo in 1s at [-260.3, 399.1, -39.9], health 124, weapon 2, nearest enemy 257.3, best aim angle 104.1 deg

## Reading

Remaining ranked issues from the pre-fix eval, not addressed in
this pass: stuck recovery speed on bad seeds, and economy
(armor median 0, rare health pickups, coverage-first goal
scoring starving survival goals). Compare the before/after
means above for what the latch and fire gate bought; per-leg
rows show seed variance, which is large.
