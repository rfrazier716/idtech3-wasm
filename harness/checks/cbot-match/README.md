# cbot-match: the client-side bot instrument drives a live match

Cbot is a test instrument, not a player replacement: it connects like
a player, decides from client-visible snapshot state only, and emits
usercmds through `CL_CreateCmd`, where the engine stamps
`serverTime`. It is compiled in only for profiling/harness builds:
run `IDT3_CBOT=1 ./tools/build.sh` first (then `cl_cbot` still
defaults off; the legs set it). The default distribution build
excludes cbot entirely so a shipped client cannot turn it on, and
`check.py`, `trace.py`, and `eval.py` fail up front on such a
`dist/` with that hint. Slice 1a proved the injection seam with inert intent.
Slice 1b steers toward visible goals, fights visible enemies, and
roams otherwise; slice 3 routes over AAS reachabilities to
entity-lump goals, and slice 2 measures prediction correction.
See `docs/cbot-campaign-plan.md`.

The match is bot-match's shape: `aggressor`, free for all, four
server bots, and the same scripted keys for the local player in every
leg, which is what makes the assertions mean something.

## Legs

- **cbot on** (`cl_cbot 1`, 2400 ticks): the console prints
  `CBOT active`, and the server ledger must show cbot-shaped traffic
  (thresholds below), not the scripted-key pattern.
- **cbot off** (`cl_cbot 0`, 600 ticks): no `CBOT` console line, and
  the scripted keys drive the local player exactly as in bot-match.
  The stronger no-perturbation evidence is bot-match's golden and
  the corpus, which never set `cl_cbot`; the cvars are read by name
  and never pre-registered, so guest cvar handles do not shift.
- **negative test** (`--negative-test`): the cbot-on leg repeats
  byte-identically (determinism), a second seed (4242, 1200 ticks)
  passes the same behavior assertions at half scale, and three
  faults each fail their named assertion for their own reason:
  `still` (no movement) fails distance traveled, `blind` (no fire
  or weapon switch) fails shots fired, and `inject` (intent
  bypassed in the host) produces the scripted-key pattern. A fault
  leg that passes its named assertion, or fails only because the
  ledger differs, is a check failure. The `no-nav` fallback leg
  (2400 ticks, aggressor) must still pass slice 1 thresholds, and
  an oa_shouse AAS-versus-no-nav pair (1200 ticks) must pass the
  1.5x area-coverage assertion, with the no-nav leg failing it in
  the AAS role.

Every leg sets the same cvars (`cl_cbot`, `cl_cbot_seed`,
`cl_cbot_debug`, `harness_cbot_fault`, plus the harness set), because
guests hold cvar numbers and one more cvar would shift them between
legs.

## Metrics and thresholds

Metrics come from the server ledger: usercmds every tick, player
snapshots once a second. Distance sums horizontal snapshot steps of
at most 420 units (teleports and respawns jump further and are not
traveled distance). Places are distinct 256-unit grid cells. Shots
evidence is ammunition spent between snapshots, respawn refills
excluded, cross-checked against attack usercmds and against an
enemy inside the local player's view cone at a snapshot endpoint.
That establishes shots fired while an enemy was in view at ledger
resolution; per-shot line of sight is cbot's own sweep and is
unit-tested in `rust/cbot`, not claimed here.

Thresholds for the 2400-tick leg, with measured values from the
slice 1b acceptance run (seed 1337) in parentheses: movement in over
half of usercmds (2070/2394), distance at least 6000 units (14938),
at least 20 places (26), yaw in at least 12 of 16 buckets (16),
pitch in at least 4 of 16 (7), at least 8 distinct forward and right
axis values (240 and 251), a jump usercmd present, at least 20
ammunition spent (130), at least 4 snapshot intervals with shots
while an enemy was in view (23), at least 60 attack usercmds (592),
at least one completed weapon switch (5 by CBOT_COMBAT counter,
6 snapshot changes), at least 5 ammunition spent from non-spawn
weapons on the main leg (8 rocket), weapon 0 in under a quarter of
usercmds (315/2394, the dead minority), and packets and rendered
scenes on all but at most 19 ticks (0 and 5). The second-seed leg
scales the duration-proportional thresholds by half; it measured
distance 6518, 23 places, 63 ammunition spent, 8 in-view shot
intervals, and 1 completed weapon switch.

The scripted-key pattern is move axes at key values only (at most 4
distinct forward and right values, against cbot's hundreds) with a
flat view pitch. The turn keys sweep yaw through many buckets and
pickups switch weapons, so neither distinguishes scripted traffic;
the inject leg measured 3 forward values, 2 right values, and 1
pitch bucket.

Slice 1b also caught a scaffold defect: the C shim read
`STAT_WEAPONS`/`STAT_ARMOR` at the unshifted indices, but the
OpenArena guest uses the missionpack layout where
`STAT_PERSISTANT_POWERUP` shifts them by one (`bg_public.h`), so
cbot saw weapons=0 and armor=the weapons bitmask and never fired or
switched. The shim now selects the layout by game directory, and
cbot additionally treats a zero bitmask with a weapon in hand as
owning that weapon. The shots and weapon-switch assertions are what
caught it; the inert slice could not.

The eval pass (EVAL.md) then caught the switch assertion itself
counting usercmd intent: `choose_weapon` blipped intent to the
preferred weapon for one frame every 2 s and back, cancelling
every switch, so only spawn-weapon ammunition was ever spent.
The desired weapon now latches until the snapshot weapon matches
or a 1500 ms timeout expires, cooldown runs between completed
switches, and an empty current weapon switches immediately.
Fire is decided on post-aim intent angles with per-class aim
budgets (hitscan 3 degrees, plasma 4, splash 5.5, shotgun 10,
railgun 1.8), and `cl_cbot_debug` prints CBOT_COMBAT counters:
fire commands with same-frame line of sight, aim-error buckets
at the gate, frames blocked solely by the aim budget, and
completed switches. The check asserts completed switches from
that counter plus non-spawn ammunition on the main leg; the
pre-latch bot scored zero on both.

## Correction measurement (slices 2a and 2b)

`check.py --correction` measures prediction correction with an
instrumented vendored cgame guest. Stock cgame prints
`Prediction miss` only above 0.1 units, censored with no denominator,
so the vendored cgame source carries a `cg_showmiss 2` print in
`cg_predict.c` emitting every correction comparison as one structured
line: correction length, comparison command time, seed snapshot time,
replay depth (commands already replayed from the seed snapshot to
reach the comparison point), whether the newer snapshot seeded
prediction, teleport flag, ground entity, and mover flag. Teleport
samples stay in the denominator and are split out; their length is
the raw origin distance with no mover adjustment or error decay.
Stock prints in the comparison branch are gated to `cg_showmiss 1`
so mode 2 lines stay scrapeable; modes 0 and 1 are unchanged. No
trap, protocol, or movement logic changes. Samples are deduplicated
by comparison point (`cmd_time`, `snap_time`) because prediction
runs per rendered frame and the same comparison can print twice when
frame pacing varies.

The guest is the baseq3 vendored cgame QVM the product build emits
(`dist/baseq3/vm/cgame.qvm`, q3lcc/q3asm), injected as
`baseoa/vm/cgame.qvm` with `sv_pure 0` for measurement runs only;
stock gameplay keeps the stock OpenArena guest. Two adaptations are
recorded honestly. The vendored guest identifies as `baseq3-1` and
the OpenArena server as `baseoa-1`, so the check patches that one
same-length identity string in the built QVM before injection. The
missionpack guest is not used because it requires `ui/hud.txt`,
which the harness pack does not carry. Compatibility gate, seed
1337, 1200 ticks, `cg_showmiss 1`: stock and identity-patched
vendored guests produced identical behavior metrics (1194 usercmds,
distance 8593, 24 places, 76 ammunition spent, 14 weapon switches)
and 5 prediction misses above 0.1 in both.

Correction legs set the same cvars in the exec config
(`cg_showmiss`, `harness_net`, `harness_net_off`): clean
(`harness_net_off 1`), determinism re-run, `cg_showmiss 0` negative
(zero samples must fail the instrument-validity assertion for that
named reason), and impaired (seeded loopback schedule
`200 150 250 2 2` over ticks 200-1000, the network-schedule
schedule), which must shift the distribution upward. The check
asserts instrument validity and impairment direction, not
old-versus-new server agreement; that comparison is slice 2b,
reported below as a finding, not asserted as a tolerance.

Measured on the current build, seed 1337, 1200 ticks: clean
n=1210, median 0, p90 0, p99 0.0162, max 924.34 (teleport/respawn
samples), rates above 0.1/1/8/32 units 0.58%/0.50%/0.41%/0.33%,
next-snapshot seeding 1195/1210, teleport 10, mover 2, replay
depth 0 for 1196 samples. Impaired: n=1220, median 0, p90 0.0239,
p99 19.00, rates 5.25%/2.54%/1.72%/0.90%, next-snapshot seeding
874/1220, replay depth 6+ for 619 samples. Determinism is
distribution-level (denominator within 5%, p99 and rate-above-1
within tolerance, max equal), because comparison points vary with
rendered-frame pacing while the server ledger stays byte-identical.

Old-versus-new (slice 2b, 2026-12-24). The old arm is branch
`cbot-baseline-c-server`: `08637a6` (last pre-M3.13 commit, G4 fix
included) with slices 1a, 1b, and 2a cherry-picked, built with
`IDT3_RUST_SERVER=0`. Flag evidence: CMake cache
`IDT3_RUST_SERVER:BOOL=OFF` and the C server files `sv_main.c` and
`sv_client.c` compiled into the product. The new arm is the
campaign tip with the Rust server. Both arms ran
`check.py --correction --negative-test` identically: aggressor,
seed 1337, 1200 ticks per leg, same bots, same instrumented
cgame, clean leg plus impaired leg (schedule `200 150 250 2 2`,
ticks 200-1000). Material divergence was defined before the runs
as clean-leg rate above 1 unit or p99 differing by more than 5x,
or a nonzero median on one arm. None occurred.

| leg | arm | n | median | p90 | p99 | max | >0.1 | >1 | >8 | >32 | next_snap | teleport | mover | replay 0 / 1-2 / 3-5 / 6+ |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| clean | C server | 1201 | 0 | 0 | 0.0162 | 924.34 | 0.58% | 0.50% | 0.41% | 0.33% | 1186/1201 | 10 | 2 | 1187 / 14 / 0 / 0 |
| clean | Rust server | 1202 | 0 | 0 | 0.0162 | 924.34 | 0.58% | 0.50% | 0.41% | 0.33% | 1187/1202 | 10 | 2 | 1188 / 14 / 0 / 0 |
| impaired | C server | 1197 | 0 | 0.0239 | 19.00 | 953.43 | 5.25% | 2.54% | 1.72% | 0.90% | 853/1197 | 8 | 10 | 381 / 41 / 156 / 619 |
| impaired | Rust server | 1213 | 0 | 0.0239 | 19.00 | 953.43 | 5.28% | 2.56% | 1.73% | 0.91% | 867/1213 | 9 | 10 | 395 / 43 / 156 / 619 |

Behavior metrics were identical on both arms in both legs, so the
matches are comparable: clean distance 8593, 76 ammunition spent,
14 weapon switches, 1194 usercmds; impaired distance 7480, 63
ammunition spent, 2 weapon switches, 1127 usercmds. Ledger line
counts matched exactly (9691 clean, 11176 impaired); ledger bytes
differ, so this is metric-level agreement, not byte identity.
Denominators differ by a few samples between arms because
comparison points vary with rendered-frame pacing; the clean
re-run on each arm repeated its distribution exactly at every
reported statistic, and the `cg_showmiss 0` negative failed its
named assertion on both arms. The large max values are
teleport/respawn samples, split out in the teleport column. The
finding is that the Rust server produces the same prediction
correction distribution as the C server it replaced, clean and
under impairment, at this seed and match shape. That is one match
shape, not a proof for all maps and loads.

## Navigation (slice 3)

Slice 3 adds AAS-graph-lite in `rust/cbot/src/nav.rs`: a five-lump
`.aas` parser (planes, areas, area settings, reachabilities, nodes)
with the version 5 header unscramble (`AAS_DData`: byte `i` XOR
`i * 119` after ident/version; lumps are plain), point-to-area
lookup over the node tree, fuzzy reachable-area lookup (most areas
have no outgoing reachabilities; only grounded/swim areas route),
Dijkstra over reachabilities filtered by travel type (rocket/BFG/
grapple excluded), and entity-lump goals (items, deathmatch spawns,
bot-roam/teleporter-dest/target points) with nominal respawn
memory. Every offset, count, and reference is bounds-checked;
synthetic-fixture unit tests cover valid routing, unscramble,
truncation, impossible counts, bad references, unreachable goals,
travel filtering, and entity extraction, with no game assets.

The C shim reads `maps/<map>.aas` through the normal filesystem on
map/server change or re-enable and offers the bytes through the
`idt3_rs_cbot_load_map` binder crossing; the entity lump comes from
`collision::Space::entity_bytes` inside Rust, so no new dependency
edge appears. A BSP checksum mismatch is reported in the
`CBOT_NAV_LOAD` debug line as a warning, never a gate. Missing,
unreadable, or invalid AAS offers nothing and slice 1 steering
takes over, which matters because a pure-server pak layout may hide
the file in deployment. The `no-nav` fault loads the graph for area
scoring but steers as slice 1, so both legs are scored by the same
point-to-area lookup: distinct AAS areas entered, printed in the
`CBOT_NAV` debug summary with travel-type mask and routed-goal
arrivals.

Routing cost is walk distance across areas plus travel penalties,
not the file's travel time, which is nearly constant per crossing
and routed through arbitrary detours. Goal scoring is
coverage-first (unvisited areas along the path), with unowned
weapons at full utility so the bot does not tour with only a
machinegun, and a 25-second floor on goal memory so it rotates
instead of camping a weapon cycle. With navigation active, movement
keeps touring while firing; range-holding combat motion only takes
over within 180 units, because otherwise every visible enemy parks
the instrument in one room.

Measured, seed 1337. Aggressor, 2400 ticks: AAS loaded (894 areas,
45 goals, checksum match), 119 areas visited, 3 routed arrivals,
travel types walk/jump/walk-off-ledge, slice 1 traffic assertions
pass (distance 18412, 165 ammunition, 26 in-view shot intervals,
22 weapon switches). No-nav fallback on aggressor: 91 areas,
slice 1 assertions pass. That ratio is 1.31x, below the 1.5x
acceptance bar: aggressor is small and steering already tours it.
The coverage assertion therefore runs on oa_shouse at 1200 ticks,
where the map is large enough for navigation to matter: 151 areas
versus 92, a 1.64x ratio, with 1 routed arrival. At 2400
ticks there the ratio compresses to about 1.43x (229 versus 160)
as the fallback eventually tours much of the map too. The no-nav
leg put in the AAS role fails the coverage assertion for its named
reason, which is what proves the assertion notices missing
navigation. Shouse behavior metrics are not asserted against slice
1 thresholds: it is a shotgun map where both legs spend little
ammunition, a map property recorded since slice 1b.

## Event trace scrubber

`trace.py` captures one headless match as a reusable playback
scrubber (generated data stays out of the repo):

    .venv/bin/python harness/checks/cbot-match/trace.py \
        --map aggressor --seed 1337 --ticks 2400 --bots 4 \
        --out ~/workspace/your_files/cbot-event-scrubber

Any map/seed/ticks/bots combination works; `--out` chooses the
scrubber directory. It runs with `cl_cbot_debug 2`, where the
shim prints one `CBOT_FRAME` line per decision: inputs (snapshot
age, bot state, snapshot entities cbot was handed), internal
state (goal, route, target and last-seen, aim and aim error,
weapon latch, stuck anchor and recovery, blacklist, roam
heading, nav area, visited count, RNG), and outputs (intent
angles/buttons/weapon/move, fire and blocked reason). Default
off; the print is part of the enumerated cbot debug surface and
deletes with it. Screenshots land every 5 ticks, embedded every
10. The scrubber is one self-contained `index.html` (plus
`data.json` without screenshots): full-match timeline with
fire/stuck/death/kill/pickup/weapon-switch/cliff-fall markers
(click jumps, events carry a +-30 frame window), play/pause/
speed, frame step, top-down AAS-area map with oriented entity
wedges, FOV cone, velocity vector, LOS line to the target, goal
path, screenshot, entity table, and the internal-state panel
with per-frame transitions highlighted. Entity health/score
join from the 1 s ledger snapshots; LOS is cbot's same-frame
sweep verdict for its target, other entities show computed
range/bearing/aim error.
