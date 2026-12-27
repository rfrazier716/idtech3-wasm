# stress-rail spec

The mechanical contract for the on-rails stress example game. Two
implementations are written against this document by different
authors: a Rust guest on the QVM libraries and a C guest on the
generated headers under q3lcc. If the two disagree, this document is
wrong or ambiguous and gets fixed first; neither implementation is
the reference. Shared numbers live in `spec.json` and reach code only
through `generated/spec_constants.h` / `generated/spec_constants.rs`
(regenerate with `tools/gen_spec.py`, verify with `--check`).

Status: S3 landed in both guests, pins reconciled to the single
set below; think logic for all five zones is implemented. S5
(right-angle color-coded zones, Ryan 2026-12-26) re-laid the map
as a staircase with per-zone colors; pins marked "S5 pin" below
and recorded in S5-REPORT.md. S4 perf numbers predate the S5
layout; S5 re-measured the primary pair. S6 (Ryan
2026-12-26, flashing lines / broken-looking turret room in the
v2 recording) spaced the rooms 832 apart with enclosed
corridors, zone-colored upper walls, and wider tracer beams;
pins marked "S6 pin", recorded in S6-REPORT.md. Both
guest scaffolds, the rail rider, zone gating, checkpoint
checksums, the four-variant build, and the parity harness exist
(S1a); movers (S1b), grenades/rockets (S2), and turrets/stress
room (S3) think logic is implemented per zone below. Pins are
marked "S1a pin" / "S1b pin" / "S2 pin" / "S3 pin" below and
recorded in S1-REPORT.md / S2-REPORT.md / S3-REPORT.md.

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

Five zone rooms in a right-angle staircase (S5 pin, S6
spacing). Zone directions are E/N/E/N/E; centers are (0,0),
(832,832), (1664,1664), (2496,2496), (3328,3328). Each room
interior is 1024 along its rail direction by 768 across,
z in [0, 384]. Consecutive rooms overlap only in a 64x64
corner square, sealed by both rooms' perimeter walls (S6
pin: S5 spaced centers 512 apart, so consecutive rooms
overlapped 384x384 with walls only on the union perimeter;
the open corner was a full-height 384-wide opening and the
camera in the turret room saw the stress room's yellow
pillars and floor straight through it, which read as broken
geometry in the v2 recording — a map layout defect, not a
renderer bug; both guests rendered it identically). Rooms
connect by enclosed L corridors 256 wide around each turn
point: incoming leg from the exited room's far edge to 128
past the turn, outgoing leg from 128 before the turn to the
entered room's near edge. Where the rail crosses a room wall
the wall has a portal doorway 256 wide with a trim header
above z = 224 in the entered zone's color, plus portal posts
and lintel at the turn point, so the next zone is visible
only framed through the doorway ahead. Corridor surfaces are
intentionally neutral gray. Pillars/cover that would fall
inside another room are omitted. Each zone has a pillar grid
and cover blocks off the rail lane (local |v| >= 144) as trace
targets, two `light` entities, and one `info_stress_zone`
marker at `(center, 64)` with keys `zone` and `zone_name`
(see `entities.json`). Spawn is `info_player_deathmatch` at
`(-384, 0, 24)`, angle 0. The game spawns all zone entities
programmatically relative to the zone markers; the map carries
no per-entity placement beyond markers, so counts are cvars,
not map edits.

Local frame (S5 pin): every spawn/think equation below is in
zone-local coordinates, u along the rail direction, v left of
the rail (CCW). World = center + u*U + v*V, U/V the axis unit
vectors: even zones (E) world = (cx + u, cy + v), odd zones
(N) world = (cx - v, cy + u). Velocities transform the same
way without the center. Yaw presentation angles add the zone
base yaw (0 even, 90 odd) where a formula gives a local yaw;
movers and visible entities are in even zones, so their yaw
formulas are unchanged in world terms.

Color coding (S5 pin, S6 upper band): each zone has one
color, `spec.json` `zone_colors_rgb`, applied to floor
(0.45x), lower wall band z in [0, 128] (0.8x), upper wall
band z in [128, 384] (0.6x; S6: S5 kept OpenArena concrete
there and the beige read as uncolored/broken beside the zone
colors), pillars/cover/portal trim (1.0x/0.8x), and ceiling
(0.25x) via shader definitions in `scripts/stressrail.shader`
shipped in every variant pk3 ($whiteimage + rgbGen const, no
binary assets), and to the cgame HUD zone name. Corridor
surfaces are neutral gray shades in the same shader file.

| Zone | Name | Color | Load under test |
|---|---|---|---|
| 0 | movers | blue (0.2, 0.45, 1.0) | 64 rail entities, one trace each per tick |
| 1 | grenades | green (0.15, 0.9, 0.3) | 128 live bouncing projectiles |
| 2 | rockets | orange (1.0, 0.45, 0.1) | 48 live missiles, cgame trails and lights |
| 3 | turrets | purple (0.65, 0.3, 1.0) | 32 hitscan traces per tick, tracer events |
| 4 | stress | yellow (1.0, 0.85, 0.1) | 240 linked visible entities, 384 unlinked thinkers, particle flood |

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

Rail arc length is tick-parameterized (S6 pin). The path is
five segments, lengths 1216, 1664, 1664, 1664, 1216 (total
7424), directions E/N/E/N/E, starting at (-384, 0), turning
at (832, 0), (832, 1664), (2496, 1664), (2496, 3328), ending
at (4160, 3328), z = 64, pitch 0. Segment boundaries fall on
ticks 70, 150, 230, 310, 380 exactly as in S5, so checkpoint
ticks, zone-entry timing, counts, and gating are unchanged;
segment speeds therefore vary: 347.4 u/s on the first/last
segments and 416 u/s on the middle three at the default
`stress_rail_speed` 256, which is now a scale reference, not
the literal speed. Effective tick `te = t * speed / 256.0f`
computed in that order; within segment k with tick range
[t0, t1], base arc length b and length L,
`s = b + L * (te - t0) / (t1 - t0)`, clamped to
STRESS_RAIL_LENGTH at te >= 380. A non-default speed remains
a perf-ramp knob, not a parity configuration. qagame sets
the player entity origin and `playerState` origin to the
path point each tick, velocity to segment direction *
segment speed `L / (t1 - t0) * 20.0f * (speed / 256.0f)`
computed in that order (zero once clamped at the end), view
yaw to the segment yaw (0 even zones, 90 odd), and the
teleport flag on tick 0 only. At a boundary tick the pose
belongs to the entered segment: position is the turn point
and velocity is the entered segment's. View yaw is not the
segment yaw at the boundary: it rotates smoothly through
the turn (S5 pin, Ryan: normal rotate, no snap). For each
boundary b in {1216, 2880, 4544, 6208}, over
s in [b - 192, b + 192] (384 units, about 1 s at segment
speeds; S6 widened the S5 256-unit window so the yaw rate
stays comparable at the faster segment speeds), with
u = (s - (b - 192)) / 384 and smoothstep
w = u*u*(3 - 2u) computed in that order, yaw =
prev_segment_yaw + delta * w, delta = +90 for even k (E to N)
and -90 for odd k (N to E); outside the windows yaw is the
segment yaw. Max yaw rate is about 7.3 degrees/tick at the
corner. qagame writes this yaw to playerState viewangles
and the player entity angles every tick; cgame additionally
interpolates origin and yaw between prev/cur snapshot
playerState with the entity lerp fraction (S5 pin), which
cannot reintroduce a snap. View height 26 on z. No bob, no
roll, no FOV kick.

Active zone follows the rail segment (S6 pin): zone is the
count of segment boundaries {1216, 2880, 4544, 6208} with
s >= boundary, so boundaries belong to the zone being
entered and tick 70 is
zone 1, 150 zone 2, 230 zone 3, 310 zone 4, and 380 zone 4 at
the clamped rail end. qagame publishes the active zone in
`playerState.stats[9]` (S5 pin, beside the S1a tick in
stats[8]); cgame HUD reads it from there, not from position.
Only the active zone's entities think, move, and are linked.
Cvar `stress_all_zones_think` (default 0) is the deliberate
exception for load stacking: when 1, inactive zones also think
but stay unlinked with `SVF_NOCLIENT`, so qagame load stacks
without snapshot cost. It changes checkpoint hashes (RNG
consumption and state advance in inactive zones) and is
therefore a perf-ramp knob, never a parity configuration. On
zone exit an entity is unlinked and frozen; on entry it resumes
from its frozen state, except projectile pools, which respawn
fresh on zone entry (below). This gating is load-bearing, not
cosmetic: the S0 snapshot spike (S0-REPORT.md) showed snapshot
selection walks entities in number order and silently drops
picks past `MAX_SNAPSHOT_ENTITIES` (256), and the one-leaf map
makes every linked entity a candidate. All zones linked at
once would be 513 candidates and the stress room would lose to
lower-numbered entities. Zone gating keeps each zone's linked
count under the cap with the temp-entity budget below. The S5
staircase does not change this reasoning: still one leaf, still
every linked entity a candidate, gating still normative.

Checkpoint ticks (default speed): 70, 150, 230, 310, 380, the
turn crossings and run end. At each, qagame prints its checksum
line (below) on the exact tick and cgame prints its own at the
first snapshot at or after that tick, labeled with the checkpoint
tick, with hash/entities/particles from that snapshot (S2 pin:
snapshot cadence is about 10 Hz at defaults and its phase skipped
tick 150 entirely in-engine, snapshot ticks 149 then 151, so
exact-tick cgame emission loses checkpoints; qagame emission stays
exact), and issues `screenshotJPEG stress-checkpoint-<tick>` so
the parity harness can compare checkpoint screenshots across
variants (S1a pin). The parity script must not `wait` in its cfg: a cfg wait
blocks the command buffer and queues the screenshot commands
until after the run, so every shot captures the same final frame
(observed in-engine, S1a). Capture executes a frame after issue
and that frame's tick varies by one between variants while the
rail moves (HUD tick 70 vs 71 in the tick-70 shot), so the
harness byte-compares the final checkpoint screenshot, where the
rail is clamped and the scene static, and requires the earlier
shots present as artifacts. The HUD tick display caps at
`STRESS_RUN_TICKS` so the final shot is stable after the run
ends. Cgame sets `refdef.time` from the tick
(`tick * STRESS_TICK_MS`), not server time, whose loading offset
varies between variants and would shift time-dependent shader
effects in screenshots. Checkpoint ticks are spec
constants, not recomputed from speed; a non-default rail speed is
a perf-ramp knob, not a parity configuration. The parity cfg
(`stress-verify.cfg`) sets `snaps 40`, `cl_maxpackets 125`,
`rate 90000`, and `sv_lanForceRate 1` so snapshots arrive one per
server tick (S2 pin: the default rate choke also halves cadence
with 128+ entity snapshots); cgame additionally walks every
snapshot since the last draw, not just the latest, processing
each snapshot's events once before its checkpoint print.

## Entities, allocation, counts

Entity numbers are allocated in this exact order at `GAME_INIT`:
player (client 0, entity 0), then zone 0..4 entity pools in zone
order (movers, grenades, rockets, turrets, visible, thinkers)
starting at entity 1, then the temp/event pool. This requires
`sv_maxclients 1` (S1a pin): the usual reservation of
`MAX_CLIENTS` player slots would push the default allocation
(961 entities) past `ENTITYNUM_MAX_NORMAL`. The game is
single-client by design; connects from client numbers other than 0
are denied. The parity harness sets `sv_maxclients 1` before the
map loads. Allocation order is observable through snapshot
truncation, so it is part of the contract. Pool sizes come from
cvars read at init, clamped: counts at least 0, `stress_visible`
at most `STRESS_VISIBLE_MAX` (248; 248 + player + 7 temp = 256,
the snapshot cap), total allocated at most `ENTITYNUM_MAX_NORMAL`.
Clamping is silent and identical in both implementations. When
the total still exceeds the cap, pools shrink from the last pool
backward (thinkers first, movers last), preserving allocation
order and earlier pools (S1a pin).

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
(S0-REPORT.md). Arbiter decision (S1a): parity and verify runs use
the full fetched OpenArena assets, never the minimal harness pack;
fallback textures would make checkpoint screenshots meaningless.
The harness pack and corpus/goldens are not modified for this
example.

Every stress entity is `ET_GENERAL` with `entityState.generic1`
set to its class tag (`STRESS_CLASS_*`; thinkers and the player
carry tag 0, since thinkers never reach a snapshot and the player
is `ET_PLAYER`), `modelindex` registered
via configstring in pool order (mover, grenade, rocket; turrets and
visible share the rocket model index), `solid` is 0 and `r.contents` is 0 for every stress entity
(S1a pin, extending the non-solid rule to movers and turrets),
`SOLID_BMODEL`-free everywhere: nothing in this game blocks the
rail, and `MASK_SOLID` traces hit world brushes only. Mins/maxs are (-16,-16,-16)
to (16,16,16) for movers, (-8,-8,-8) to (8,8,8) for projectiles,
(-16,-16,0) to (16,16,32) for turrets and visible entities.
`trajectory` type is `TR_INTERPOLATE` with base origin updated
every tick; cgame interpolates between snapshots as usual.

Temp/event entities come from the temp pool in round-robin order,
live exactly one snapshot (spawned during a tick, freed at the
start of the next), `eType = ET_EVENTS + event`, origin at the
event position, `eventParm` as specified per event. Budget: at
most 7 temp entities live in any tick in zone 4, at most 32 in
other zones, keyed to the active zone even when inactive zones
think and emit under `stress_all_zones_think` (S2 pin). If the budget or pool is exhausted, the event is
dropped and a dropped-event counter increments; the counter is in
the checksum, so dropping behavior is parity-visible. Event
numbers are this game's own (`STRESS_EV_*`): explosion, bounce,
tracer, launch. `eventParm` for explosion is the pool index of
the projectile; for tracer, the turret index; bounce and launch
carry 0.

## Initial state (S1a pin)

Pools are fully initialized at `GAME_INIT`, before any tick, so a
checkpoint over a zone that has not thought yet is still defined.
Movers take their lane/row origin with y from the triangle wave at
their drawn phase, velocity zero, trace-fraction state 0, yaw 90
while the wave is increasing (phase < 0.5) else 270. Grenades and
rockets take spawn origin and velocity from their spawn equations
and staggered initial life. Turrets take their fixed origin,
velocity zero, angles zero until their zone implementation aims
them. Visible entities take grid origin with bob at tick 0,
velocity zero, yaw `(i * 15) % 360`. Thinkers take origin and
velocity zero, accumulator 0, state from their RNG draw. The
player's class tag is 0 and life/phase state is 0. The velocity
hashed at a checkpoint is the entity's maintained velocity field:
rail velocity for the player, projectile velocity for grenades and
rockets, zero for every other class unless a zone section above
says otherwise.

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
update in step 3 only while zone 4 is active. All zone equations
below are zone-local (u, v) per the S5 local frame; "zone center
+ (a, b, z)" means local (a, b, z) mapped through that frame.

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
travel: 90 when tri is increasing, 270 when decreasing. (S1b pin:
per tick, phase advances first, the new origin is computed from
the advanced phase, the trace runs previous origin to new origin,
then origin and yaw commit; yaw is 90 when the advanced phase is
< 0.5, else 270, the same rule as initial state. The stored trace
fraction is quantized as `floor(fraction * 256.0f + 0.5f)`, round
half up, fraction in [0, 1]. Movers think unlinked under
`stress_all_zones_think` with the same equations and no snapshot
presence; hashed velocity stays zero.)

S1b pins (ambiguities the paragraph above left open, pinned by
the Rust implementation; the C implementation must match or the
pin changes, not either code silently): per-tick order is advance
phase, compute new origin, trace previous-to-new, then commit
origin/phase/trace state/yaw and relink (or sync state unlinked
under `stress_all_zones_think`). Trace fraction quantization to
1/256 is round half away from zero, the same rule as checksum
quantization: `floor(fraction * 256.0f + 0.5f)` for fraction in
[0, 1], so the stored value is in [0, 256]; implementations get
the exact integer first (floor trap in C, truncating cast in
Rust), never a bare QVM float-to-int cast of the sum. Yaw uses
the initial-state boundary: 90 while phase < 0.5f, else 270, so
phase exactly 0.5f faces 270. Movers think on every tick zone 0
is active including tick 0, and under `stress_all_zones_think`
on every tick regardless of active zone, staying unlinked.
Maintained velocity stays zero (initial-state pin); only origin,
phase, trace state, and yaw change.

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

S2 pins (grenades): zone entry respawns the pool fresh in step 2
of the entry tick, before think, with staggered life as at init
and RNG draws in pool index order, so the pool also moves on the
entry tick; this applies under `stress_all_zones_think` too.
Expiry respawn (step 4 of the following tick) uses full life 80,
draws in pool index order, and the respawned grenade does not
move on its respawn tick. Between expiry and respawn the entity
stays linked (or unlinked under `stress_all_zones_think`) at its
final origin with post-bounce velocity and life 0, and does not
think. Respawn step 4 processes pools in zone order (grenades
before rockets), only for the active zone plus every zone under
`stress_all_zones_think`; a pending projectile in a frozen zone
waits. Under `stress_all_zones_think` zones think in ascending
zone order. The bounce equations apply as written even when the
trace plane normal is zero (startsolid, fraction 0); there is no
special case. When bounce and expiry fire on the same tick both
events emit, bounce first; bounce event origin is the trace
endpos with `eventParm` 0, explosion origin is the final origin
with `eventParm` the pool index. Grenades emit no launch event.
Projectile angles stay zero.

### Rockets (zone 2)

Spawn on zone entry and expiry: origin at zone center +
(-448, lane_v, 64 + (i / 16) * 96) local, where lane_v is two
banks clear of the rail (S5 pin, Ryan: no clipping through
rockets): `i % 16 < 8 ? -320 + (i % 16) * 32 : 96 + ((i % 16)
- 8) * 32`, so |lane_v| in [96, 320] and the nearest rocket
lane is 96 units lateral from the rail camera path. Velocity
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

S2 pins (rockets): per tick the rocket moves and traces first,
then life decrements; impact (fraction < 1) puts the origin at
the trace endpos, expiry without impact at the candidate origin,
either way exactly one explosion event at that origin with
`eventParm` the pool index, life is set to 0, and respawn
follows the grenade respawn rules above (full life 60, step 4
next tick, no move on the respawn tick). Zone entry respawns
fresh as grenades, staggered life, and every rocket spawn after
init (zone entry and expiry respawn) emits a launch event at the
spawn origin with `eventParm` 0, subject to the temp budget;
init spawns emit nothing. Launch events emit in pool index
order, entry launches in step 2, respawn launches in step 4
after that tick's think events.

S2 pins (cgame particles): one local ring pool for trail and
explosion smoke, capacity `clamp(stress_particles, 0, 2048)`,
oldest overwritten. Particle time is tick milliseconds (snapshot
tick * 50); a particle is alive on `[birth, birth + life)`.
Trail particles: life 1000 ms, size 12, zero velocity, spawned
in snapshot order during scene build. Explosion particles: 24
per explosion event, life 500 ms, size 16, velocity from one
xorshift step over
`number*374761393 + frame_count*668265263 + index*2246822519`
(wrapping u32), components `((byte/255) - 0.5) * 160` x/y and
`(byte/255) * 120` z, bytes low to high; frame_count is drawn
frames completed, from 0, incremented once per drawn frame, so
its value during event processing counts frames already drawn.
Events are processed once per snapshot (walking every snapshot
since the last draw), in snapshot order, before any checkpoint
print for that snapshot (sounds and explosion particles there;
re-rendering a snapshot does not re-fire them), so the checkpoint
particle count includes that snapshot's explosion particles but
not that frame's trail spawns. Event sounds are uncapped, played
in snapshot entity order (S2 pin). Smoke shader `smokePuff`
registers after the sounds, before the HUD charset; quads are
billboards `origin +/- viewaxis[1]*size +/- viewaxis[2]*size`
advanced by `velocity * age`, alpha fading linearly over life
(truncating conversion; in C the floor trap, since the QVM
float-to-int cast rounds to nearest).

### Turrets (zone 3)

Turret `i` fixed at zone center + (-448 + (i % 8) * 128,
(i / 8 % 2 == 0) ? -320 : 320, 32 + (i / 16) * 128) local.
Each tick it traces from its origin toward a target point:
rail origin plus offset `((i % 5) - 2) * 32` along the zone v
axis (S5: -X for zone 3) and `((i % 3) - 1) * 32` on z.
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

S3 pins (turrets, reconciled): the trace uses the turret's own mins/maxs, pass self,
from the fixed origin to the target point (rail origin at the
current tick, offsets as above); the trace fraction is stored quantized
to 1/256 as `floor(fraction * 256.0f + 0.5f)` and hashed in the
checkpoint exactly as mover trace state, otherwise turret trace
state would be in no checkpoint hash. Angles: yaw =
`atan2(dy, dx)`, pitch = `-atan2(dz, sqrt(dx*dx + dy*dy))` for
d = target - origin, converted to degrees as `* 180.0f / pi`
after the atan2; presentation only, excluded from the checksum.
Tracer events emit in pool index order, subject to the temp
budget keyed to the active zone. Turrets think unlinked under
`stress_all_zones_think` with the same equations and events.
Maintained velocity stays zero. Cgame beam: source is the
`eventParm`-th turret-class entity in snapshot order; if absent
(truncation) the beam is skipped and the sound still plays.
Beams live [birth, birth + 100 ms) in tick milliseconds, stored
in event order, drawn as smoke-shader quads start to end with
half-width 3.5 units along viewaxis[2], modulate
(255, 220, 120) (S6 visual pin: S5's half-width 2 beams read
as thin flashing lines in the recording; widened/brightened
in both cgams identically, life/counts/logic unchanged),
alpha fading linearly over life with truncating conversion.

### Stress room (zone 4)

Visible entity `i`: grid position zone center +
(-440 + (i % 12) * 80, -330 + (i / 12 % 5) * 165
+ ((i / 12 % 5) == 2 ? 96 : 0), 48 + (i / 60) * 80) local
(S5 pin: center row shifted 96 off the rail lane, same
clearance rule as rockets), for i < 240 at default count; counts above
240 wrap the grid: grid position uses `g = i % 240` in place of
`i`, with z raised by `16.0f * (i / 240)` (S1a pin). Bob and yaw
keep using the unwrapped `i`. Bob: phase
`p = ((tick + i * 7) % 80) as f32 / 80.0f`, origin z = base z +
`24.0f * tri(p)`. Yaw = `(tick * 2 + i * 15) % 360` degrees,
integer arithmetic. No traces for visible entities: their load is
snapshot, interpolation, and rendering.

Thinkers are unlinked and invisible. Thinker `i` holds a u32 state
seeded at init by one RNG draw. While zone 4 is active, each tick:
state = xorshift step(state); accumulator += (state >> 8) as f32 *
(1.0f / 16777216.0f). Every 16th tick, staggered `(tick + i) % 16
== 0`, it also traces from zone center + (0, -320 + (i % 16) * 40,
64) local toward +u 512 units, `MASK_SOLID`, pass ENTITYNUM_NONE, and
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

S3 pins (stress room, reconciled): per tick visible entities update first in pool
order, then thinkers in pool order, then the sound-start events
below. Visible origin is recomputed from the grid formula each
tick with bob phase from the current tick, so on zone entry the
pool jumps to the current tick's bob/yaw rather than resuming a
frozen phase. Thinkers think while zone 4 is active and also
unlinked under `stress_all_zones_think`; their trace is a point
trace (zero mins/maxs), pass `ENTITYNUM_NONE`, from zone center
+ (0, -320 + (i % 16) * 40, 64) local to that start + (512, 0, 0)
local (zone 4 is even, so world +X), and
the raw trace fraction is added to the accumulator after the
xorshift draw; the trace runs every 16th tick staggered
`(tick + i) % 16 == 0` per the spec text above. Maintained velocity stays zero for both pools.
Sound starts: each tick zone 4 thinks it emits 7 launch
events (the launch sound in cgame) at visible entities
`(tick * 7 + k) % visible_count` for k in 0..7, `eventParm` 0,
subject to the budget; with no visible entities it emits none.
Particle flood: spawn after the snapshot entities (and their
rocket trails) in scene build, into the same ring pool; spawn
index k in 0..128 within the frame; position from one xorshift
step over `frame_count*668265263 + k*2246822519 + 2654435769`
(wrapping u32), bytes low to high, mapped into the volume
center (zone 4 center, 128) with extents x +/-440,
y +/-330, z +/-96 as `((byte/255) - 0.5) * extent*2` per axis;
velocity (0, 0, -32), life 2000 ms, size 16; birth is the
current tick time, so a checkpoint count (printed during
snapshot walk, before that frame's spawns) counts flood
particles from earlier frames still alive.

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
unknown classes are skipped. HUD is one line: active zone name
(in the zone color, S5 pin) and tick, drawn top-left, plus the
checkpoint hash after each checkpoint. No menus, no scoreboard.
Interpolation is standard snapshot interpolation; the rail
rider's own origin and yaw interpolate between snapshots (S5
pin, Rail section) without prediction. Smoke particle
billboards use the snapshot view yaw for their axis (S5 pin),
else quads are edge-on in the northbound zones; beam quads keep
the up axis, which is yaw-invariant at pitch 0.

## Checkpoint checksum

FNV-1a 32-bit: hash starts 2166136261, for each byte: hash ^=
byte; hash *= 16777619 (wrapping). Input, in order: tick (i32 LE),
active zone (i32 LE), RNG state (u32 LE), dropped-event counter
(i32 LE), then the player, then every entity of every pool in
allocation order (pools 0-5; zone 4 splits into the visible pool
and the thinker pool), each as: class tag (i32
LE), origin quantized `round(coord * 8.0f)` per component (i32 LE,
round half away from zero), velocity quantized the same way, life
or phase-state (i32 LE; movers: trace fraction quantized to 1/256;
thinkers: state u32 LE then accumulator quantized to 1/8).
(S1b pin: the checksum originally covered only the player and the
active zone pool. Every checkpoint tick belongs to zones 1-4, so
zone 0 mover state was in no checkpoint hash and mover parity was
unevidenced by the default parity run, a defect both S1b executors
found independently. Hashing all pools at every checkpoint means
frozen zones cannot drift silently after the rail leaves them, and
the same protection covers the S2/S3 zones as their think logic
lands. The cgame checksum stays snapshot-bound by design: it
evidences what the client was told, not total simulation state.)
Printed via `trap_Print` exactly:
`STRESS_CHECKPOINT tick=<t> zone=<z> hash=<8 lowercase hex>\n`.

cgame prints `STRESS_CG_CHECKPOINT tick=<t> entities=<n>
particles=<n> hash=<hex>\n` where hash is FNV-1a over snapshot
entity count (i32 LE) then each snapshot entity in snapshot order:
number, class tag, quantized origin as above. This catches
snapshot truncation and ordering differences that qagame cannot
see. cgame tick is carried by qagame in `playerState.stats[8]`
(S1a pin, replacing a server-time formula): engine level time can
jump by more than one tick during loading under `fixedtime`
(observed in-engine: tick 70 at level time 3750 with init at 0 in
the Rust variant, while the C variant stayed aligned), so
`snapshot.serverTime` does not identify the simulation tick.
`stats[8]` is written by qagame every tick and read by cgame from
the snapshot playerState; snapshots before tick 0 produce no
checkpoint. `CS_LEVEL_START_TIME` is still published for
diagnostics but is not the tick source. Quantization note (S1a,
observed in-engine): the QVM float-to-int cast rounds to nearest
in this engine, so implementations must not implement
round-half-away quantization as a truncating cast of `v + 0.5`;
the C guests use the `floor`/`ceil` traps to get the exact
integer first.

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

S4 numbers predate the S5 layout change; S5 re-ran the primary
c-c vs rust-rust interleaved pairs and reports per-zone median
frame work and fps (S5-REPORT.md), host/software-GL caveat
labeled there. Perf runs: full rail run, no `fixedtime`, same dist, only the pk3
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

Campaign evidence also includes a side-by-side recording of the C
and Rust implementations running the rail (Ryan, 2026-12-26; S4
deliverable, attached to the campaign PR, not committed, following
the cbot video precedent). Shape: wall-clock runs with no
`fixedtime`, start-synced, composited into one video with the C and
Rust sides labeled and an elapsed-time overlay. The video continues
until both sides finish, so a slower implementation visibly lags
and its longer playtime is itself evidence; the two sides are never
time-normalized or speed-matched. The recording is perf evidence,
not a parity gate: parity stays `fixedtime` plus checkpoint
checksums. Nothing in the scaffold blocks it: the rail is
input-free and deterministic in path, checkpoint screenshots mark
progress, and the HUD shows zone and tick.

Under each side of that recording, a "thinking" sparkline shows
where CPU frame time went (Ryan approved 2026-12-26), composited
from a per-frame series log that the S4 report also charts. The
split is three bands: guest instructions (qagame and cgame
stacked, so the two stay distinguishable; "cgame" in Ryan's
shorthand for this means VM guest code generally), trap servicing
(engine code run on the guest's behalf, its own band), and engine
remainder. A second trace shows trap calls per second. GPU
execution is excluded: the scene is identical across variants, so
it cancels; software-GL rasterization sits in engine remainder,
and captures must be labeled with the host they ran on. The ui
module is not replaced by this example and runs OpenArena's, so
VM total here means qagame + cgame. The instrumentation is gated
engine work (default-off cvar in the `r_perfCounters` pattern,
with gate on/off overhead pairs reported), approved as an S4
slice sequenced after S3 with a careful rebase; S1a records the
requirement only and builds nothing for it. This supersedes the
"no engine timing hooks" line above for that one gated slice.

S4 pin (instrumentation, landed S4a): the gate is the cvar
`vm_perfSeries`, default 0. While on, `Com_Frame` emits one
console line per frame, wall measured after pacing:

    vm-perf frame=N wall_ms=W instr_qagame=I instr_cgame=J traps=T guest_ms=G trap_ms=S engine_ms=E

`instr_*` are interpreter instruction counts per module
(counted interpreter loop; the gate-off loop is uncounted and
pays no per-instruction cost), `traps` is qagame+cgame trap
dispatches, `guest_ms`/`trap_ms` sum both modules, and
`engine_ms` is the remainder `wall - guest - trap` clamped at
zero. Trap calls per second derives as `traps / wall_ms`.
Qagame accumulates in the runtime host and drains into the
frame bucket after each `SV_Frame`, so qagame work between
frames (packet events, resumes) reports in the next frame;
cgame accumulates in the C VM shim per activation (the product
cgame path), with nested activations (a trap that re-enters
cgame, e.g. `SCR_UpdateScreen`) netted out of the outer trap
segment so bands do not double-count. Deferred qagame trap
effects settled by the binder after the sink returns count as
engine remainder, as does everything after the final frame's
drain. Toggling the gate takes effect for cgame immediately
and for qagame at the next `SV_Frame`. Gate off emits no
series lines and changes no behavior; gate on/off overhead
pairs are S4b measurement, on the measurement host. Clock
resolution is browser-dependent (observed whole-millisecond
coarsening in headless Firefox), so per-frame guest/trap
milliseconds are quantized and noisy on short segments;
instruction counts are exact. S4b compositing smooths the
millisecond bands over a window rather than trusting single
frames.

## Open items pinned by spikes or deferred

- Snapshot budget numbers (240 default, 248 max, 7 temp in zone 4)
  are pinned by the S0 snapshot spike: 256 cap, number-order
  traversal, silent drop. See S0-REPORT.md.
- Asset names verified against full fetched OpenArena; harness
  pack coverage is insufficient. Decided S1a: full assets for
  verify/parity runs.
- Guest memory 2 MiB and q3asm 4 MiB ceilings: entity arena at
  spec counts fits with headroom (S0-REPORT.md estimate); cvar
  ramps exist to find the walls deliberately in S3/S4.
- Whether screenshots stay byte-identical with particles and
  dynamic lights is an S2/S3 question; the ledger rule above
  governs if they do not.
