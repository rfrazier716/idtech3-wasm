# Cbot eval, 2026-12-24

Headless matrix: aggressor and oa_shouse, seeds 1337/4242/7/99,
2400 ticks (120 s at sv_fps 20), cbot versus four server bots, nav on;
plus aggressor seed 1337 no-nav. Raw summary:
`harness/checks/cbot-match/eval-results.json`. Trajectories:
`docs/images/cbot-eval-trajectories.jpg`.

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
score and deaths are.

## Results

| map | seed | fault | distance | areas | arrivals | stuck eps/time | longest | wall-facing | ammo | nothing %ammo | aim median deg | deaths | score |
|---|---:|---|---:|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|
| aggressor | 1337 | none | 18412 | 119 | 3 | 2 / 2s (1.9%) | 1s | 0s | 165 | 60.6% | 50.9 | 8 | 0 |
| aggressor | 4242 | none | 16221 | 75 | 2 | 10 / 12s (11.0%) | 2s | 2s | 110 | 27.3% | 55.63 | 5 | 1 |
| aggressor | 7 | none | 14008 | 66 | 1 | 14 / 19s (18.6%) | 2s | 6s | 206 | 60.2% | 68.14 | 9 | 0 |
| aggressor | 99 | none | 17397 | 103 | 0 | 4 / 9s (8.4%) | 5s | 1s | 145 | 32.4% | 65.13 | 6 | 0 |
| oa_shouse | 1337 | none | 13335 | 229 | 1 | 6 / 16s (16.5%) | 8s | 1s | 19 | 47.4% | 79.13 | 14 | 0 |
| oa_shouse | 4242 | none | 20145 | 277 | 1 | 2 / 2s (2.0%) | 1s | 1s | 32 | 34.4% | 39.35 | 13 | 0 |
| oa_shouse | 7 | none | 24616 | 247 | 2 | 2 / 2s (1.9%) | 1s | 0s | 28 | 7.1% | 33.85 | 9 | 1 |
| oa_shouse | 99 | none | 18327 | 239 | 1 | 5 / 11s (11.1%) | 7s | 1s | 26 | 38.5% | 32.07 | 12 | 0 |
| aggressor | 1337 | no-nav | 13977 | 91 | 0 | 11 / 25s (23.4%) | 13s | 2s | 111 | 44.1% | 71.64 | 6 | 0 |

Nav-on means across eight legs: {"distance": 17807.62, "areas": 169.38, "arrivals": 1.38, "stuck_seconds": 9.12, "stuck_pct": 8.93, "wall_facing_seconds": 1.5, "ammo_spent": 91.38, "shooting_nothing_pct_ammo": 38.49, "aim_median_deg": 53.02, "deaths": 9.5, "score": 0.25}.

## Failure episodes

- shooting-nothing aggressor seed 1337 tick 240: 9 ammo in 1s at [-187.6, 588.8, 121.2], health 123, weapon 2, nearest enemy 208.2, best aim angle 39.7 deg
- shooting-nothing aggressor seed 1337 tick 1260: 9 ammo in 1s at [-336.9, 861.4, -39.9], health 83, weapon 2, nearest enemy 229.1, best aim angle 63.3 deg
- stuck aggressor seed 4242 tick 1420: 2s at [-653.0, 267.2, -4.6], health 123, machinegun, nearest enemy 225.7, wall-facing proxy False
- stuck aggressor seed 4242 tick 1900: 2s at [385.9, -4.6, -39.9], health 123, machinegun, nearest enemy 214.0, wall-facing proxy False
- shooting-nothing aggressor seed 4242 tick 1600: 10 ammo in 1s at [-644.3, 381.6, -39.9], health 114, weapon 2, nearest enemy 310.6, best aim angle 124.8 deg
- shooting-nothing aggressor seed 4242 tick 420: 4 ammo in 1s at [303.9, -79.1, 152.1], health 114, weapon 2, nearest enemy 127.6, best aim angle 79.3 deg
- stuck aggressor seed 7 tick 920: 2s at [-197.7, 779.2, -39.9], health 120, machinegun, nearest enemy 280.7, wall-facing proxy False
- stuck aggressor seed 7 tick 1080: 2s at [128.9, -384.9, -135.9], health 124, machinegun, nearest enemy 931.7, wall-facing proxy False
- shooting-nothing aggressor seed 7 tick 1140: 9 ammo in 1s at [-72.9, -384.9, -103.9], health 121, weapon 2, nearest enemy 107.4, best aim angle 132.5 deg
- shooting-nothing aggressor seed 7 tick 1720: 9 ammo in 1s at [624.9, 368.9, 152.1], health 110, weapon 2, nearest enemy 293.0, best aim angle 72.6 deg
- stuck aggressor seed 99 tick 1320: 5s at [128.9, -384.9, -135.9], health 102, machinegun, nearest enemy 401.9, wall-facing proxy False
- stuck aggressor seed 99 tick 1040: 2s at [624.9, 368.9, 152.1], health 116, machinegun, nearest enemy 871.0, wall-facing proxy False
- shooting-nothing aggressor seed 99 tick 1360: 9 ammo in 1s at [128.9, -384.9, -135.9], health 100, weapon 2, nearest enemy 445.3, best aim angle 94.7 deg
- shooting-nothing aggressor seed 99 tick 140: 6 ammo in 1s at [-191.1, 842.4, -39.9], health 125, weapon 2, nearest enemy 85.3, best aim angle 56.4 deg
- stuck oa_shouse seed 1337 tick 560: 8s at [68.4, 975.1, 344.1], health 99, shotgun, nearest enemy 742.2, wall-facing proxy False
- stuck oa_shouse seed 1337 tick 1980: 4s at [-1382.2, -1234.0, 294.5], health 24, shotgun, nearest enemy 1400.1, wall-facing proxy False
- shooting-nothing oa_shouse seed 1337 tick 100: 1 ammo in 1s at [-640.2, -189.5, 298.8], health 125, weapon 3, nearest enemy 292.2, best aim angle 71.2 deg
- shooting-nothing oa_shouse seed 1337 tick 500: 1 ammo in 1s at [-286.3, 1410.7, 381.5], health 122, weapon 3, nearest enemy 335.0, best aim angle 29.4 deg
- shooting-nothing oa_shouse seed 4242 tick 1100: 1 ammo in 1s at [-496.9, 516.9, 664.1], health 35, weapon 3, nearest enemy 272.6, best aim angle 52.3 deg
- shooting-nothing oa_shouse seed 4242 tick 1160: 1 ammo in 1s at [267.5, 880.9, 521.4], health 35, weapon 3, nearest enemy 169.2, best aim angle 19.0 deg
- shooting-nothing oa_shouse seed 7 tick 920: 1 ammo in 1s at [735.9, -1568.7, 341.5], health 125, weapon 3, nearest enemy 276.4, best aim angle 14.3 deg
- shooting-nothing oa_shouse seed 7 tick 940: 1 ammo in 1s at [589.1, -1744.9, 356.0], health 124, weapon 3, nearest enemy 201.6, best aim angle 69.4 deg
- stuck oa_shouse seed 99 tick 920: 7s at [-138.1, 15.1, 684.7], health 121, shotgun, nearest enemy 341.7, wall-facing proxy False
- shooting-nothing oa_shouse seed 99 tick 720: 1 ammo in 1s at [-76.2, 1271.0, 344.1], health 124, weapon 3, nearest enemy 299.5, best aim angle 98.6 deg
- shooting-nothing oa_shouse seed 99 tick 740: 1 ammo in 1s at [20.4, 1360.9, 327.1], health 107, weapon 3, nearest enemy 299.5, best aim angle 106.9 deg
- stuck aggressor seed 1337 tick 2000: 13s at [624.9, 368.9, 152.1], health 104, machinegun, nearest enemy 750.3, wall-facing proxy False
- stuck aggressor seed 1337 tick 1200: 3s at [474.1, 263.7, -39.9], health 104, machinegun, nearest enemy 438.6, wall-facing proxy False
- shooting-nothing aggressor seed 1337 tick 640: 11 ammo in 1s at [180.0, 493.8, -39.9], health 122, weapon 2, nearest enemy 120.9, best aim angle 56.7 deg
- shooting-nothing aggressor seed 1337 tick 680: 7 ammo in 1s at [-269.7, 408.5, -39.9], health 120, weapon 2, nearest enemy 136.8, best aim angle 88.6 deg

## Reading: where it succeeds, where it fails

Succeeds: it tours. Mean 17,808 units and 169 AAS areas per 120 s
leg, median speed roughly 240-307 u/s, nav beats no-nav on the
paired aggressor seed (119 vs 91 areas, 2 s vs 25 s stuck, 18,412
vs 13,977 distance). It picks up weapons and stays alive about
87% of snapshots.

Fails, ranked by evidence:

1. Weapon switching never lands. Across all eight nav legs the
   only ammunition spent is machinegun on aggressor and shotgun on
   oa_shouse, although snapshots show rocket, lightning, railgun
   and plasma owned with ammunition, and usercmd weapon values
   blip to the preferred weapon for exactly one cmd every 2 s
   (for example lightning at 10 isolated cmds, machinegun between).
   `choose_weapon` returns the preferred weapon once, sets a 2 s
   cooldown, then returns the still-current old weapon on the next
   frame, cancelling the switch before the game completes it.
   Fix: latch the desired weapon until snapshot weapon equals it
   or a timeout expires; cooldown applies between completed
   switches. This is the single largest combat defect: score
   totals 2 frags against 76 deaths across eight legs while
   fighting four server bots with the spawn weapon.
2. Fire discipline and aim tracking. Mean 38.5% of ammunition is
   spent in shooting-nothing intervals by the endpoint-cone proxy,
   up to 60.6% on aggressor seed 1337; aim is within 10 degrees of
   the nearest enemy in only about 8% of snapshots on average.
   The proxy overstates some of this (mid-second crossings), but
   the video symptom is real in the data. Likely contributors:
   firing is decided before `aim_toward` updates aim that frame,
   aim lag 0.42 with snapshot-age target positions, and no
   last-seen fire cutoff measured in frames. Fix after weapon
   latch: decide fire on the post-aim intent angles, tighten the
   machinegun aim budget, and add a per-shot debug counter
   (target visible, aim error at fire) so this stops being a proxy.
3. Stuck recovery is too slow on bad seeds. Mean 9.1 stuck seconds
   per leg, 8.9% of alive intervals, worst nav leg 16 s with an
   8 s episode; no-nav paired leg 25 s with a 13 s episode at one
   origin. Route-goal progress timeout is 9 s and stuck recovery
   cycles jump-strafe, back-off, roam over multiple 750 ms checks
   without blacklisting the route goal until the third cycle.
   Fix: blacklist or repath the route goal on the second stuck
   cycle, shorten progress timeout when displacement is near zero,
   and treat repeated stuck at the same origin across seeds as a
   reachability-step defect list.
4. Economy: armor median is 0 on every leg and health pickups are
   rare (0-4 intervals per leg) while critical-health time reaches
   30% of snapshots. Coverage-first goal scoring starves survival
   goals. Fix: raise health/armor utility earlier, before critical.
5. Weapon-switch thrash in intent on oa_shouse (52-78 cmd weapon
   changes per leg) is the same latch defect seen from the other
   side; it should collapse once switching lands.

No behavior tuning was done in this eval pass.
