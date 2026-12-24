# cbot-match: the client-side bot instrument drives a live match

Cbot is a test instrument, not a player replacement: it connects like
a player, decides from client-visible snapshot state only, and emits
usercmds through `CL_CreateCmd`, where the engine stamps
`serverTime`. Slice 1a proved the injection seam with inert intent.
Slice 1b steers toward visible goals, fights visible enemies, and
roams otherwise; navigation (AAS) is slice 3 and correction
measurement is slice 2. See `docs/cbot-campaign-plan.md`.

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
  ledger differs, is a check failure.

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
at least one weapon switch (14), weapon 0 in under a quarter of
usercmds (315/2394, the dead minority), and packets and rendered
scenes on all but at most 19 ticks (0 and 5). The second-seed leg
scales the duration-proportional thresholds by half; it measured
distance 6518, 23 places, 63 ammunition spent, 8 in-view shot
intervals, and 22 weapon switches.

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
