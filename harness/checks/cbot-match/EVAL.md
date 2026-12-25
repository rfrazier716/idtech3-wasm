# Cbot eval, 2026-12-24

Headless matrix: aggressor and oa_shouse, seeds 1337/4242/7/99,
2400 ticks (120 s at sv_fps 20), cbot versus four server bots, nav on;
plus aggressor seed 1337 no-nav. Raw summary:
`harness/checks/cbot-match/eval-results.json` (before:
`eval-results-before.json`). Trajectories:
`docs/images/cbot-eval-trajectories.jpg`.

## Before/after: delta-angle fix + tuning (2026-12-24)

Before is the original matrix in `eval-results-before.json`, same
maps, seeds, ticks, and bots; after includes the weapon latch,
the delta-angle fix, and combat/economy tuning. The root defect
was in the shim: cl.viewangles is usercmd space and the game
adds ps.delta_angles to command angles, so stamping cbot's
absolute intent into cl.viewangles rotated every shot and strafe
by the spawn delta (about 90 degrees of yaw on aggressor). The
bot aimed within a degree in its own diagnostics and fired
perpendicular to the target on the server. The shim now converts
both ways. Tuning on top: led aim points, faster tracking,
range-scaled fire budgets, weapon stickiness, combat strafing
with break-off when outgunned, objective-first route scoring
(armor over weapons), route goal cleared on death and
blacklisted after repeated stuck cycles, ledge guard.

Nav-on means before: {"distance": 17807.62, "areas": 169.38, "arrivals": 1.38, "stuck_seconds": 9.12, "stuck_pct": 8.93, "wall_facing_seconds": 1.5, "ammo_spent": 91.38, "shooting_nothing_pct_ammo": 38.49, "aim_median_deg": 53.02, "deaths": 9.5, "score": 0.25}.

Nav-on means after: {"distance": 22595.62, "areas": 178.88, "arrivals": 1.62, "stuck_seconds": 6.25, "stuck_pct": 5.67, "wall_facing_seconds": 0, "ammo_spent": 230.12, "shooting_nothing_pct_ammo": 5.59, "aim_median_deg": 23.16, "deaths": 4.25, "score": 13.75}.

Ammunition by weapon across nav legs, before:
{"machinegun": 629, "shotgun": 102}. After:
{"machinegun": 1308, "lightning": 196, "rocket": 51, "plasma": 225, "shotgun": 49, "railgun": 12}.

Score/deaths across nav legs, before:
2/
76.
After:
110/
34.

Reading the deltas honestly: score/deaths across the eight nav
legs goes from 2/76 (KDR 0.03) to the totals above (KDR over 3),
well past the 1:2 target on every leg. The delta-angle fix is
most of it: a controlled 1v1 trace went from 0 kills / 8 deaths
to 7 / 0 with no other change in that step. Shooting-nothing
proxy and aim median collapse in the means above. Armor pickups
happen on every leg but armor median is still 0 on most legs:
armor is spent in fights faster than the route replaces it, and
health pickups remain rare on aggressor. Stuck time remains the
main movement defect on aggressor.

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

## Results (after delta-angle fix + tuning)

| map | seed | fault | distance | areas | arrivals | stuck eps/time | longest | wall-facing | ammo (by weapon) | completed switches | nothing %ammo | aim median deg | deaths | score |
|---|---:|---|---:|---:|---:|---|---:|---:|---|---:|---:|---:|---:|---:|
| aggressor | 1337 | none | 18936 | 97 | 1 | 5 / 6s (5.4%) | 2s | 0s | 221 (machinegun:127,lightning:57,rocket:12,plasma:25) | 6 | 0.5% | 43.46 | 4 | 12 |
| aggressor | 4242 | none | 19533 | 106 | 4 | 5 / 8s (7.0%) | 3s | 0s | 251 (machinegun:129,plasma:107,rocket:2,shotgun:10,railgun:3) | 29 | 1.2% | 33.18 | 3 | 19 |
| aggressor | 7 | none | 17741 | 75 | 2 | 10 / 17s (15.3%) | 3s | 0s | 284 (machinegun:116,plasma:93,railgun:4,lightning:71) | 17 | 0.7% | 31.69 | 4 | 19 |
| aggressor | 99 | none | 18355 | 122 | 3 | 8 / 13s (12.3%) | 4s | 0s | 235 (machinegun:174,lightning:40,shotgun:5,rocket:11,railgun:5) | 19 | 6.0% | 29.89 | 7 | 19 |
| oa_shouse | 1337 | none | 25560 | 267 | 2 | 1 / 1s (0.9%) | 1s | 0s | 248 (machinegun:222,shotgun:9,lightning:17) | 51 | 4.0% | 12.07 | 6 | 12 |
| oa_shouse | 4242 | none | 26839 | 219 | 0 | 0 / 0s (0.0%) | 0s | 0s | 191 (shotgun:11,machinegun:180) | 46 | 11.0% | 12.41 | 2 | 11 |
| oa_shouse | 7 | none | 29005 | 276 | 1 | 1 / 2s (1.7%) | 2s | 0s | 150 (machinegun:116,shotgun:4,rocket:19,lightning:11) | 34 | 8.7% | 17.59 | 2 | 8 |
| oa_shouse | 99 | none | 24796 | 269 | 0 | 3 / 3s (2.8%) | 1s | 0s | 261 (shotgun:10,machinegun:244,rocket:7) | 48 | 12.6% | 5.0 | 6 | 10 |
| aggressor | 1337 | no-nav | 15067 | 64 | 0 | 10 / 12s (11.2%) | 2s | 0s | 329 (machinegun:288,railgun:2,plasma:38,rocket:1) | 9 | 1.8% | 20.18 | 7 | 20 |

Nav-on means across eight legs: {"distance": 22595.62, "areas": 178.88, "arrivals": 1.62, "stuck_seconds": 6.25, "stuck_pct": 5.67, "wall_facing_seconds": 0, "ammo_spent": 230.12, "shooting_nothing_pct_ammo": 5.59, "aim_median_deg": 23.16, "deaths": 4.25, "score": 13.75}.

## Combat counters (cbot-side)

- aggressor seed 1337 none: fire_cmds 534 (LOS 534), aim error at fire le2 518 / le5 13 / gt5 3, blocked by aim budget 82, switches completed 5
- aggressor seed 4242 none: fire_cmds 687 (LOS 687), aim error at fire le2 668 / le5 13 / gt5 6, blocked by aim budget 65, switches completed 27
- aggressor seed 7 none: fire_cmds 571 (LOS 571), aim error at fire le2 557 / le5 14 / gt5 0, blocked by aim budget 71, switches completed 13
- aggressor seed 99 none: fire_cmds 659 (LOS 659), aim error at fire le2 646 / le5 11 / gt5 2, blocked by aim budget 62, switches completed 16
- oa_shouse seed 1337 none: fire_cmds 669 (LOS 669), aim error at fire le2 663 / le5 4 / gt5 2, blocked by aim budget 63, switches completed 49
- oa_shouse seed 4242 none: fire_cmds 529 (LOS 529), aim error at fire le2 514 / le5 12 / gt5 3, blocked by aim budget 83, switches completed 46
- oa_shouse seed 7 none: fire_cmds 602 (LOS 602), aim error at fire le2 572 / le5 23 / gt5 7, blocked by aim budget 65, switches completed 33
- oa_shouse seed 99 none: fire_cmds 769 (LOS 769), aim error at fire le2 747 / le5 19 / gt5 3, blocked by aim budget 82, switches completed 50
- aggressor seed 1337 no-nav: fire_cmds 705 (LOS 705), aim error at fire le2 693 / le5 12 / gt5 0, blocked by aim budget 107, switches completed 8

## Failure episodes

- stuck aggressor seed 1337 tick 1400: 2s at [-258.1, 126.1, -231.9], health 28, rocket, nearest enemy 246.8, wall-facing proxy False
- shooting-nothing aggressor seed 1337 tick 1480: 1 ammo in 1s at [-152.1, 180.1, -231.9], health 23, weapon 5, nearest enemy 194.8, best aim angle 38.2 deg
- stuck aggressor seed 4242 tick 940: 3s at [-270.6, 133.5, -231.9], health 105, shotgun, nearest enemy 239.9, wall-facing proxy False
- stuck aggressor seed 4242 tick 860: 2s at [-252.8, 138.7, -231.9], health 109, shotgun, nearest enemy 176.2, wall-facing proxy False
- shooting-nothing aggressor seed 4242 tick 160: 3 ammo in 1s at [-184.2, 79.7, -231.9], health 113, weapon 2, nearest enemy 278.2, best aim angle 43.3 deg
- stuck aggressor seed 7 tick 120: 3s at [-248.3, 119.1, -39.9], health 108, machinegun, nearest enemy 365.8, wall-facing proxy False
- stuck aggressor seed 7 tick 320: 3s at [-260.1, 153.3, -231.9], health 30, plasma, nearest enemy 291.1, wall-facing proxy False
- shooting-nothing aggressor seed 7 tick 740: 1 ammo in 1s at [-620.0, 332.1, 152.1], health 122, weapon 7, nearest enemy 298.7, best aim angle 57.4 deg
- shooting-nothing aggressor seed 7 tick 2220: 1 ammo in 1s at [-191.2, 838.5, -39.9], health 43, weapon 8, nearest enemy 595.9, best aim angle 42.1 deg
- stuck aggressor seed 99 tick 1040: 4s at [-272.4, 160.4, -231.9], health 55, rocket, nearest enemy 161.1, wall-facing proxy False
- stuck aggressor seed 99 tick 1640: 2s at [155.4, 2.8, 328.1], health 44, shotgun, nearest enemy 180.7, wall-facing proxy False
- shooting-nothing aggressor seed 99 tick 1160: 8 ammo in 1s at [-267.8, 143.4, -231.9], health 55, weapon 2, nearest enemy 193.7, best aim angle 51.0 deg
- shooting-nothing aggressor seed 99 tick 800: 6 ammo in 1s at [-270.4, 132.2, 184.1], health 124, weapon 2, nearest enemy 283.7, best aim angle 69.9 deg
- shooting-nothing oa_shouse seed 1337 tick 2080: 5 ammo in 1s at [1.2, -53.7, 408.1], health 51, weapon 2, nearest enemy 295.8, best aim angle 1.1 deg
- shooting-nothing oa_shouse seed 1337 tick 1600: 4 ammo in 1s at [1560.3, 363.1, 248.1], health 80, weapon 3, nearest enemy 1182.2, best aim angle 1.6 deg
- shooting-nothing oa_shouse seed 4242 tick 2280: 10 ammo in 1s at [524.5, -94.0, 344.1], health 100, weapon 2, nearest enemy 1533.5, best aim angle 0.3 deg
- shooting-nothing oa_shouse seed 4242 tick 2300: 9 ammo in 1s at [696.2, 150.7, 344.1], health 100, weapon 2, nearest enemy 1434.9, best aim angle 0.3 deg
- stuck oa_shouse seed 7 tick 1980: 2s at [-138.9, -84.8, 425.3], health 54, machinegun, nearest enemy 709.8, wall-facing proxy False
- shooting-nothing oa_shouse seed 7 tick 1020: 7 ammo in 1s at [683.9, 831.8, 344.1], health 121, weapon 5, nearest enemy 1062.9, best aim angle 0.7 deg
- shooting-nothing oa_shouse seed 7 tick 820: 3 ammo in 1s at [1619.9, -32.3, 248.1], health 116, weapon 5, nearest enemy 1282.2, best aim angle 0.5 deg
- shooting-nothing oa_shouse seed 99 tick 1120: 11 ammo in 1s at [789.6, 410.3, 328.1], health 117, weapon 2, nearest enemy 768.3, best aim angle 0.4 deg
- shooting-nothing oa_shouse seed 99 tick 1800: 9 ammo in 1s at [-377.2, -1674.8, 312.1], health 34, weapon 2, nearest enemy 1488.3, best aim angle 1.3 deg
- stuck aggressor seed 1337 tick 540: 2s at [289.0, -0.4, -39.9], health 58, machinegun, nearest enemy 357.2, wall-facing proxy False
- stuck aggressor seed 1337 tick 2120: 2s at [-116.3, -321.9, -71.9], health 100, machinegun, nearest enemy 709.3, wall-facing proxy False
- shooting-nothing aggressor seed 1337 tick 1020: 6 ammo in 1s at [279.0, 257.4, -39.9], health 111, weapon 8, nearest enemy 328.0, best aim angle 59.2 deg

## Reading

KDR target (at least 1:2) is met on every leg. Remaining
ranked issues: stuck seconds on aggressor, armor median still 0
on most legs despite armor pickups every leg, rare health
pickups, and aim that is now strong enough that skill knobs
(error cone, lag) are a difficulty choice rather than a defect.
Per-leg rows show seed variance, which is large.
