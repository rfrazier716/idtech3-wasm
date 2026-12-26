# stress-rail spec

The mechanical contract for the on-rails stress example game. Two
implementations are written against this document by different
authors: a Rust guest on the QVM libraries and a C guest on the
generated headers under q3lcc. If the two disagree, this document is
wrong or ambiguous and gets fixed first; neither implementation is
the reference. Shared numbers live in `spec.json` and reach code only
through `generated/spec_constants.h` / `generated/spec_constants.rs`
(regenerate with `tools/gen_spec.py`, verify with `--check`).

Status: S0. Spec, map skeleton, and ceiling spikes only. No guest
logic exists yet; S1 adds scaffolds, the rail, movers, and the parity
harness.

## Shape

A mod in the push-cube mold: `fs_game=stressrail` layered over
OpenArena assets, map `maps/stressrail.bsp`, game and cgame QVMs, no
ui module (the engine falls back to OpenArena's). Four pk3 variants
(c-c, c-rust, rust-c, rust-rust) swap only the guest modules. No
engine changes, no extension traps, stock trap table only, so the
modules owe stock Q3 nothing beyond the ABI they already use.

The player is a rail rider. qagame owns the player entity and moves
it along a fixed path; usercmds are idle and ignored except for
connect/begin bookkeeping. cgame renders from the snapshot. There is
no pmove, no prediction of consequence, no weapons in player hands,
no score. Real bot clients are out: the map compiler produces a
one-leaf BSP with no AAS. "Bots" are scripted mover entities.

## Map and zones

Authored in caulk (`map/make-map.py` drives caulk-mcp), exported to
`map/stressrail.map`, compiled by
`examples/push-cube/tools/map2bsp.py` (axis-aligned boxes, one leaf,
one PVS cluster that sees itself). Everything is potentially visible
from everywhere, which is deliberate worst case and removes PVS
variance between runs. It also means snapshot selection sees every
linked entity in the map; see zone gating below.

Five zone rooms along +X. Zone `i` (0..4) interior:
x in `[i*1024-512, i*1024+512]`, y in `[-384, 384]`, z in `[0, 384]`.
Centers x = 0, 1024, 2048, 3072, 4096. Divider walls at the shared
boundaries have a central opening y in `[-96, 96]`, z in `[0, 192]`.
Each zone has a pillar grid and cover blocks off the rail lane
(|y| >= 144) as trace targets, two `light` entities, and one
`info_stress_zone` marker at `(center, 0, 64)` with keys `zone` and
`zone_name` (see `entities.json`). Spawn is
`info_player_deathmatch` at `(-384, 0, 24)`, angle 0. The game
spawns all zone entities programmatically relative to the zone
markers; the map carries no per-entity placement beyond markers, so
counts are cvars, not map edits.

| Zone | Name | Load under test |
|---|---|---|
| 0 | movers | 64 rail entities, one trace each per tick |
| 1 | grenades | 128 live bouncing projectiles |
| 2 | rockets | 48 live missiles, cgame trails and lights |
| 3 | turrets | 32 hitscan traces per tick, tracer events |
| 4 | stress | 240 linked visible entities, 384 unlinked thinkers, particle flood |

## Tick model

`sv_fps 20`. One tick is exactly 50 ms of game time; `dt = 0.05f`
in every equation below, written as that literal, never derived
from wall time. Game time is `tick * 50` ms, tick counting from 0
at the first `GAME_RUN_FRAME` after level start.

Parity runs pin determinism the harness way: `fixedtime 50`,
`harness_seed 1337`, scripted idle input, ledger samples and
screenshots. Perf runs drop `fixedtime` and measure wall-clock
frame time over the full rail run with interleaved variant pairs
(see Measurement). The simulation must not read wall time, engine
`rand()`, or cvar values mid-run in either mode; cvars are read
once at `GAME_INIT` (game) / `CG_INIT` (cgame).

## Rail

Player origin at tick `t`:
`x = min(STRESS_RAIL_START_X + speed * 0.05f * t, STRESS_RAIL_END_X)`,
`y = 0`, `z = 64`, yaw 0 (+X), pitch 0. Default speed 256 u/s
(cvar `stress_rail_speed`), so 12.8 units/tick, run length
4864 units, 380 ticks (19 s). The multiplication order above is
normative: `speed * 0.05f` first, then `* t`, then add. qagame sets
the player entity origin and `playerState` origin to this each
tick, velocity to `(speed, 0, 0)` (zero once clamped at the end),
and the teleport flag on tick 0 only. cgame view origin is the
snapshot player origin plus view height 26 on z; view angles are
yaw 0, pitch 0. No bob, no roll, no FOV kick.

Active zone is the zone whose x-range contains the rail x, clamped
to 0..4. Only the active zone's entities think, move, and are
linked. On zone exit an entity is unlinked and frozen; on entry it
resumes from its frozen state, except projectile pools, which
respawn fresh on zone entry (below). This gating is load-bearing,
not cosmetic: the S0 snapshot spike (S0-REPORT.md) showed snapshot
selection walks entities in number order and silently drops picks
past `MAX_SNAPSHOT_ENTITIES` (256), and the one-leaf map makes
every linked entity a candidate. All zones linked at once would be
513 candidates and the stress room would lose to lower-numbered
entities. Zone gating keeps each zone's linked count under the cap
with the temp-entity budget below.

Checkpoint ticks (default speed): 70, 150, 230, 310, 380, the
divider crossings and run end. At each, qagame prints its checksum
line (below) and cgame prints its own. Checkpoint ticks are spec
constants, not recomputed from speed; a non-default rail speed is
a perf-ramp knob, not a parity configuration.

## Entities, allocation, counts

Entity numbers are allocated in this exact order at `GAME_INIT`:
player (client 0), then zone 0..4 entity pools in zone order
(movers, grenades, rockets, turrets, visible, thinkers), then the
temp/event pool. Allocation order is observable through snapshot
truncation, so it is part of the contract. Pool sizes come from
cvars read at init, clamped: counts at least 0, `stress_visible`
at most `STRESS_VISIBLE_MAX` (248; 248 + player + 7 temp = 256,
the snapshot cap), total allocated at most `ENTITYNUM_MAX_NORMAL`.
Clamping is silent and identical in both implementations.

| Pool | Default | Cvar | Linked when active | Model |
|---|---|---|---|---|
| movers | 64 | `stress_movers` | yes | `models/players/sarge/lower.md3` |
| grenades | 128 | `stress_grenades` | yes | `models/ammo/grenade1.md3` |
| rockets | 48 | `stress_rockets` | yes | `models/ammo/rocket/rocket.md3` |
| turrets | 32 | `stress_turrets` | yes | `models/ammo/rocket/rocket.md3` |
| visible | 240 | `stress_visible` | yes | `models/ammo/rocket/rocket.md3` |
| thinkers | 384 | `stress_thinkers` | never (`SVF_NOCLIENT`, unlinked) | none |
| temp pool | 64 | (constant) | on event | none |

Asset existence was verified in the fetched OpenArena pk3s, not in
the minimal harness pack, which lacks most of these names
(S0-REPORT.md). S1 must decide: run with full fetched assets, or
extend the harness pack. Until then these names are verified
against full OpenArena only.

Every stress entity is `ET_GENERAL` with `entityState.generic1`
set to its class tag (`STRESS_CLASS_*`), `modelindex` registered
via configstring in pool order (mover, grenade, rocket; turrets and
visible share the rocket model index), `solid` non-solid for
projectiles and visible entities, `SOLID_BMODEL`-free everywhere:
nothing in this game blocks the rail. Mins/maxs are (-16,-16,-16)
to (16,16,16) for movers, (-8,-8,-8) to (8,8,8) for projectiles,
(-16,-16,0) to (16,16,32) for turrets and visible entities.
`trajectory` type is `TR_INTERPOLATE` with base origin updated
every tick; cgame interpolates between snapshots as usual.

Temp/event entities come from the temp pool in round-robin order,
live exactly one snapshot (spawned during a tick, freed at the
start of the next), `eType = ET_EVENTS + event`, origin at the
event position, `eventParm` as specified per event. Budget: at
most 7 temp entities live in any tick in zone 4, at most 32 in
other zones. If the budget or pool is exhausted, the event is
dropped and a dropped-event counter increments; the counter is in
the checksum, so dropping behavior is parity-visible. Event
numbers are this game's own (`STRESS_EV_*`): explosion, bounce,
tracer, launch. `eventParm` for explosion is the pool index of
the projectile; for tracer, the turret index; bounce and launch
carry 0.

## RNG

One xorshift32 stream in qagame, seeded at `GAME_INIT` from
`stress_seed` (default 1337; seed 0 is replaced by 1337). Step,
all arithmetic wrapping u32:

```
x ^= x << 13;  x ^= x >> 17;  x ^= x << 5;  return x;
```

`rng_f32()` is `(next() >> 8) as f32 * (1.0f / 16777216.0f)`, in
[0, 1). Consumption order is normative: at init, movers in index
order draw phase, then grenade pool draws spawn parameters in
index order, then rockets, then thinkers draw initial state.
During the run, respawns draw in pool index order within the tick,
after movement. cgame has no RNG stream; particle variation derives
from a hash of (entity number, frame count, particle index) with
the same xorshift step applied once, so cgame cannot desync qagame
and needs no seed agreement beyond the spec.

All simulation math is f32. No f64, no libm trig in qagame or
cgame simulation paths. Periodic motion uses the triangle wave
below. Where an equation is written, operation order is normative.

Triangle wave: for phase `p` in [0, 1),
`tri(p) = 1.0f - 4.0f * abs(p - 0.5f)` is not used; the normative
form is `tri(p) = p < 0.5f ? (4.0f * p - 1.0f) : (3.0f - 4.0f * p)`,
in [-1, 1], computed exactly as written.

## Zone behavior

Per tick, in order: (1) free last tick's temp entities; (2) advance
rail, determine active zone, link/unlink on transition; (3) active
zone entities update in pool index order; (4) respawns for pools
that need them, index order; (5) checkpoint print if due. Thinkers
update in step 3 only while zone 4 is active.

### Movers (zone 0)

Mover `i`: lane x = zone center - 448 + (i % 16) * 64, row
z = 64 + (i / 16) * 64 (integer division), amplitude 320 on y,
period `4.0f + (i % 4) as f32` seconds. Phase `p` starts at
`rng_f32()` at init and advances `p += 0.05f / period`, wrapping
by subtracting 1.0f when >= 1.0f. Origin y = `320.0f * tri(p)`,
x and z fixed. Each tick, before moving, trace from previous
origin to new origin with mover mins/maxs against world only
(`MASK_SOLID`, pass entity = self); the trace fraction quantized
to 1/256 is stored in the entity's checksum state. Position comes
from the equation regardless of trace result: the trace is load
and checksum input, not collision response. Yaw faces direction of
travel: 90 when tri is increasing, 270 when decreasing.

### Grenades (zone 1)

Pool of live projectiles, respawned on zone entry and on expiry.
Spawn: origin at zone center + (-384 + (i % 8) * 96, -256 +
(i / 8 % 4) * 128, 320), velocity from three `rng_f32()` draws in
x, y, z order: `vx = (r - 0.5f) * 240.0f`,
`vy = (r - 0.5f) * 240.0f`, `vz = 100.0f + r * 200.0f`. Life
80 ticks. Per tick, in order: `vz -= STRESS_GRAVITY * 0.05f`;
candidate origin = origin + velocity * 0.05f componentwise;
trace segment origin -> candidate, projectile mins/maxs,
`MASK_SOLID`, pass self. If fraction < 1: origin = trace endpos;
reflect velocity about the trace plane normal:
`d = vx*nx + vy*ny + vz*nz` summed left to right;
`v -= (1.0f + STRESS_BOUNCE_RESTITUTION) * d * n` componentwise;
then tangential friction: recompute `d2` the same way and
`v = v * STRESS_BOUNCE_FRICTION + d2 * (1.0f - STRESS_BOUNCE_FRICTION) * n`
componentwise. Emit a bounce event if impact speed
(`abs(d)` before reflection) > 150.0f, subject to the temp budget.
If fraction == 1: origin = candidate. Decrement life; at 0, emit
explosion event at origin and mark for respawn next tick (step 4
of the following tick, drawing fresh spawn parameters). Stagger:
initial life is `80 - (i % 80)` so expiries spread across ticks.

### Rockets (zone 2)

Spawn on zone entry and expiry: origin at zone center +
(-448, -320 + (i % 16) * 40, 64 + (i / 16) * 96), velocity
`(STRESS_ROCKET_SPEED, (rng_f32() - 0.5f) * 60.0f,
(rng_f32() - 0.5f) * 60.0f)`, draws in y then z order. Life
60 ticks, initial life `60 - (i % 60)`. Per tick: candidate =
origin + velocity * 0.05f; trace as grenades. On fraction < 1 or
life expiry: explosion event at trace endpos (or origin), respawn
next tick. No gravity, no steering. Launch event on spawn.
cgame owns the trail: one smoke particle per rocket per rendered
frame at the interpolated origin, life 1.0 s, plus a dynamic light
(radius 128, color 1.0/0.6/0.3) at each rocket origin each frame.
Dynamic lights are presentation only and excluded from checksums.

### Turrets (zone 3)

Turret `i` fixed at zone center + (-448 + (i % 8) * 128,
(i / 8 % 2 == 0) ? -320 : 320, 32 + (i / 16) * 128). Each tick it
traces from its origin toward a target point: rail origin plus
offset `((i % 5) - 2) * 32` on y and `((i % 3) - 1) * 32` on z.
Trace `MASK_SOLID`, pass self. Every 4th tick, staggered by
`(tick + i) % 4 == 0`, it emits a tracer event at the trace endpos
with `eventParm = i`, and cgame draws a beam from turret origin
(looked up by index from the snapshot) to the event origin for
100 ms. Turret yaw/pitch in the snapshot point at the target using
the trap `atan2` only for presentation angles; angles are excluded
from the qagame checksum so trig choice cannot break parity. (If
an implementation prefers, it may leave angles zero; screenshots
then differ and that is a divergence to ledger, so both should
implement the angles.)

### Stress room (zone 4)

Visible entity `i`: grid position zone center +
(-440 + (i % 12) * 80, -330 + (i / 12 % 5) * 165,
48 + (i / 60) * 80), for i < 240 at default count; counts above
240 wrap the grid with a +16 z offset per wrap. Bob: phase
`p = ((tick + i * 7) % 80) as f32 / 80.0f`, origin z = base z +
`24.0f * tri(p)`. Yaw = `(tick * 2 + i * 15) % 360` degrees,
integer arithmetic. No traces for visible entities: their load is
snapshot, interpolation, and rendering.

Thinkers are unlinked and invisible. Thinker `i` holds a u32 state
seeded at init by one RNG draw. While zone 4 is active, each tick:
state = xorshift step(state); accumulator += (state >> 8) as f32 *
(1.0f / 16777216.0f). Every 16th tick, staggered `(tick + i) % 16
== 0`, it also traces from zone center + (0, -320 + (i % 16) * 40,
64) toward +X 512 units, `MASK_SOLID`, pass ENTITYNUM_NONE, and
adds the trace fraction to its accumulator. Accumulators and
states are checksum input. Thinkers exist to load qagame past the
snapshot cap; if they ever become visible, the spec is broken.

cgame particle flood: while the snapshot contains any visible-class
entity, cgame maintains `stress_particles` (default 2048) local
particles in a ring pool, spawning 128 per rendered frame at
positions hashed from (frame count, particle index) inside the
stress room volume, velocity downward 32 u/s, life 2.0 s, smoke
sprite. Particle count actually alive is printed in the cgame
checkpoint line; exact particle positions are presentation and are
not parity-checked beyond the alive count at checkpoints under
`fixedtime` (where frame count is deterministic).

## cgame presentation duties

Register models and sounds in this order at `CG_INIT`: mover model,
grenade model, rocket model; sounds
`sound/weapons/grenade/hgrenb1a.wav` (bounce),
`sound/weapons/grenade/grenlf1a.wav` (launch),
`sound/weapons/rocket/rocklx1a.wav` (explosion),
`sound/weapons/machinegun/machgf1b.wav` (tracer). On events: play
the mapped sound at the event origin (channel auto), spawn 24
smoke particles on explosion, draw tracer beams as specified.
Render every snapshot entity of a known class with its model;
unknown classes are skipped. HUD is one line: active zone name and
tick, drawn top-left, plus the checkpoint hash after each
checkpoint. No menus, no scoreboard. Interpolation is standard
snapshot interpolation; the rail rider's own origin is taken from
playerState without prediction.

## Checkpoint checksum

FNV-1a 32-bit: hash starts 2166136261, for each byte: hash ^=
byte; hash *= 16777619 (wrapping). Input, in order: tick (i32 LE),
active zone (i32 LE), RNG state (u32 LE), dropped-event counter
(i32 LE), then for each allocated entity in number order that
belongs to the active zone pool or is the player: class tag (i32
LE), origin quantized `round(coord * 8.0f)` per component (i32 LE,
round half away from zero), velocity quantized the same way, life
or phase-state (i32 LE; movers: trace fraction quantized to 1/256;
thinkers: state u32 LE then accumulator quantized to 1/8).
Printed via `trap_Print` exactly:
`STRESS_CHECKPOINT tick=<t> zone=<z> hash=<8 lowercase hex>\n`.

cgame prints `STRESS_CG_CHECKPOINT tick=<t> entities=<n>
particles=<n> hash=<hex>\n` where hash is FNV-1a over snapshot
entity count (i32 LE) then each snapshot entity in snapshot order:
number, class tag, quantized origin as above. This catches
snapshot truncation and ordering differences that qagame cannot
see. cgame tick is the snapshot server time / 50.

## Parity criteria and divergence ledger

Parity run passes when, across c-c, rust-c, c-rust, rust-rust under
identical seed and script: all qagame checkpoint lines are
identical, all cgame checkpoint lines are identical, ledger state
samples match within harness tolerance, and screenshots are
byte-identical. Any mismatch is a defect in an implementation or
in this spec. Intentional divergences (for example a presentation
choice one implementation cannot match) go in a divergence ledger
in this directory with evidence and arbiter sign-off; silently
loosening a check to pass is prohibited, and harness/check fixes
must prove they tighten or faithfully restore, with a negative
test.

## Measurement protocol (summary; S4 owns the details)

Perf runs: full rail run, no `fixedtime`, same dist, only the pk3
variant swapped, interleaved randomized pairs in the `tools/perf.py`
style, at least 5 pairs per comparison. Report median frame time
primary, p95/p99 and jitter as guardrails, ratios with raw values,
module sizes for both guests, and the cvar counts used. Primary
comparison rust-rust vs c-c; diagonals attribute qagame vs cgame.
No engine timing hooks in this campaign; if the guest delta is
buried under renderer noise, that is an escalation, not a quiet
engine change. Reported numbers come from the designated
measurement host, never the authoring VM. Size is reported, never
gated.

## Open items pinned by spikes or deferred

- Snapshot budget numbers (240 default, 248 max, 7 temp in zone 4)
  are pinned by the S0 snapshot spike: 256 cap, number-order
  traversal, silent drop. See S0-REPORT.md.
- Asset names verified against full fetched OpenArena; harness
  pack coverage is insufficient. S1 decision required.
- Guest memory 2 MiB and q3asm 4 MiB ceilings: entity arena at
  spec counts fits with headroom (S0-REPORT.md estimate); cvar
  ramps exist to find the walls deliberately in S3/S4.
- Whether screenshots stay byte-identical with particles and
  dynamic lights is an S2/S3 question; the ledger rule above
  governs if they do not.
