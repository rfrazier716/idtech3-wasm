# S3 report: turrets and stress room (both guests, reconciled)

Status: implemented in both guests and reconciled to the single
pin set in `spec.md`. Think logic for all five zones is complete.
Four-variant parity is proven in one environment (below).

## What landed

- Zone 3 turrets: fixed origin, one trace per turret per tick
  with the turret's own mins/maxs toward the rail origin plus
  the spec y/z offset, pass self; trace fraction stored
  quantized `floor(fraction * 256 + 0.5)` and hashed like mover
  trace state. Tracer event every 4th tick staggered by
  `(tick + i) % 4 == 0` at the trace endpos with
  `eventParm = i`, presentation yaw/pitch from `atan2`.
- Zone 4 visible entities: grid origin recomputed from the spec
  formula each tick, bob on z from the absolute tick (entry
  jumps to current bob/yaw), integer yaw, no traces.
- Zone 4 thinkers: unlinked `SVF_NOCLIENT`, xorshift state step
  and accumulator gain per tick, staggered point trace every
  16th tick (`(tick + i) % 16 == 0`, spec text) adding its raw
  fraction to the accumulator after the xorshift draw. State
  and accumulator are checksum input.
- Zone 4 sound starts: 7 launch events per think tick at
  visible entities `(tick * 7 + k) % visible_count`, k in 0..7,
  `eventParm` 0, subject to the zone-4 temp budget of 7; none
  with no visible entities.
- Cgame tracer beams: stored in event order, expired pruned on
  insert, start looked up by turret class order in the event's
  snapshot (absent turret means no beam, sound still plays),
  100 ms life in tick milliseconds, smoke-shader quads
  half-width 2 along viewaxis[2] of `AnglesToAxis(0,0,0)`,
  modulate (255, 200, 80), alpha fading linearly (truncating).
- Cgame particle flood: 128 spawns per rendered frame while a
  visible-class entity is in the snapshot, after the entity
  loop, into the same ring pool. Position from one xorshift
  step over `frame_count*668265263 + k*2246822519 + 2654435769`
  (wrapping u32), bytes low to high, volume center
  (zone 4 center x, 0, 128), extents x +/-440, y +/-330,
  z +/-96 as `((byte/255) - 0.5) * extent*2`; velocity
  (0, 0, -32), life 2000 ms, size 16.

## Divergence settlements (arbiter decisions)

The independent C and Rust implementations pinned divergent
choices; reconciliation settled them as follows, with the C
guest changing in each case except the last:

1. Turret trace: Rust pin wins (own mins/maxs, quantized
   fraction hashed). C had a point trace and no stored state.
2. Sound starts: Rust pin wins (7 launch events/tick). C had
   no zone-4 events.
3. Beam and particle-flood cgame scheme: Rust wholesale. C had
   a 64-entry beam ring with ribbon geometry and a per-axis
   flood hash.
4. Thinker trace cadence/order, visible advance, angle
   formulas: spec text governs (16th-tick staggered trace,
   xorshift then accumulator then trace; absolute-tick bob;
   `atan2 * 180 / pi`); both sides already agreed.
5. Visible entry behavior (absolute-tick jump): both agreed.

## Parity defect found and fixed during reconciliation

The first four-variant run in one environment failed: C-game
variants (c-c, c-rust) and Rust-game variants (rust-c,
rust-rust, repeat) each agreed internally, including
byte-identical screenshots within each side, but the two sides
differed at every checkpoint from tick 70. This was the C
executor's hash-drift flag, and it was not environment drift:
per-pool diagnostic hashes (temporary instrumentation, removed)
showed player and pools 0, 2, 3, 4, 5 identical at tick 70,
with only the grenade pool and the RNG state differing. The
Rust guest had consumed exactly 3 extra RNG draws (one grenade
spawn): it respawned expired projectiles in step 4 of the
expiry tick, while the S2 pin and the C guest respawn in step
4 of the following tick. The C RNG state at tick 70 also
matched an independent Python simulation of the spec draw
count (1312 draws). Fix: Rust `respawn_pending` now holds
expiry tick + 1 and step 4 respawns only marks from earlier
ticks, for both grenades and rockets. Note this divergence
predates S3 (both behaviors are in the S2 commits), so the S2
report's hash table describes the Rust-side values; the
reconciled values below are the C-side values both guests now
emit. Why the S2 reconciliation run reported agreement is not
established by this slice.

## Verification actually run

- `tools/gen_spec.py --check`: ok. `--self-test`: ok, mutated
  copies rejected.
- `verify.py --self-test`: pass, corrupted checksum rejected.
- `build.sh`: clean. `build-rust.py`: clean, four variant pk3s.
- In-engine verify, all four variants plus rust-rust repeat,
  full OpenArena assets, one environment: **STRESS VERIFY:
  pass**, exit 0. All five runs emit identical game and cgame
  checkpoint lines, and all five checkpoint screenshots are
  byte-identical across every variant and the repeat.
- `./tools/sanity.py --quick`: clean.
  `tools/check-no-assets.sh --staged`: ok.

Checkpoint lines (identical all variants + repeat):

| tick | game hash | cgame entities | particles | cgame hash |
|---|---|---|---|---|
| 70 | `e48fc7c7` | 129 | 24 | `945ae33c` |
| 150 | `76f62142` | 80 | 48 | `da60b378` |
| 230 | `5a375ea0` | 40 | 1752 | `09bf14de` |
| 310 | `12298c4e` | 247 | 0 | `809787c7` |
| 380 | `84cffb98` | 247 | 2048 | `3fdc88cb` |

Tick 230's 40 entities are 32 turrets plus 8 tracer temp
entities. Tick 310/380's 247 are 240 visible plus 7 sound-start
temp entities, just under the 256 snapshot cap. Tick 310
particles are 0 (checkpoint print precedes that frame's flood
spawns, rocket trails expired); by tick 380 the flood saturates
the 2048 ring, honest but weakly discriminating there, as at
tick 230 (1752, discriminating). Final screenshot sha256
`97604659ce41714cee6e4716e4cb550adb9eaf7ecae39a350d634b1e6e2e5a11`,
identical across variants.

Module sizes (reported, not gated): C game 21652 bytes,
C cgame 15536; Rust game 232760, Rust cgame 139528.

## Environment provenance

Verify dist: `examples/stress-rail/build/dist-full`, engine
files symlinked from `~/workspace/idtech3-rust-qvm-m4/dist`,
eight full baseoa pk3s symlinked from
`~/workspace/idtech3-wasm/dist/baseoa`, harness venv python
(`~/workspace/idtech3-wasm/.venv`). Engine file hashes at run
time: `ioquake3.wasm` sha256
`0a79793cec7ed64f730d94b9fae121f741ca78a0436abc812abcf8fa71713096`
(3286807 bytes), `ioquake3.js`
`441a3967e50f6b2c8c6f49f76de16cc230955ea8f5fa15322d063960bd89c240`,
`index.html`
`4307c41543dda1da5f9dfd42e02fc74a461fd72fc275069fa5d818f2993ba9ac`,
`ioquake3-config.json`
`0c1b139bf702c095ccaa46121024e66df33df9b6d0a84128b4ed433cc3e0f837`.
The hash-drift flag is resolved above as a guest behavior
difference, not dist drift: both sides ran this same dist.

## Unverified

- `stress_all_zones_think` zones 3-4 implemented per reconciled
  pins but not exercised in-engine (perf-ramp knob, never a
  parity configuration), including the budget-7 tracer drop
  with zone 4 active.
- Dropped-event total is inside the game hash, not printed
  separately (diagnostic run: 28 by tick 150, both sides).
- S1a's independent Python spec simulation was not re-run
  against S3 state; the tick-70 RNG draw count was simulated
  for the parity defect above.
