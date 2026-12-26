# S3 report: turrets and stress room (C guest)

Status: implemented in the C guest on branch `stress-s3-c` from
`6649b6a` (S2 reconciled). The Rust guest is implemented in
parallel from the same spec; cross-variant parity is the
arbiter's merge gate and is not claimed here. This completes
think logic for all five zones in the C guest.

## What landed

- Zone 3 turrets (`code/game/stress_game.c`): fixed origin, one
  point trace per turret per tick toward the rail origin plus
  the spec y/z offset, tracer event every 4th tick staggered by
  `(tick + i) % 4 == 0` at the trace endpos with
  `eventParm = i`, presentation yaw/pitch from the trap `atan2`.
- Zone 4 visible entities: grid origin recomputed from the spec
  formula each tick, bob on z from the absolute tick, integer
  yaw, no traces.
- Zone 4 thinkers: unlinked `SVF_NOCLIENT`, xorshift state step
  and accumulator gain per tick, staggered point trace every
  16th tick adding its fraction to the accumulator. State and
  accumulator are checksum input.
- Cgame tracer beams (`code/cgame/stress_cgame.c`): 64-entry
  ring, start looked up by turret class order in the event's
  snapshot, 100 ms life in tick milliseconds, camera-facing
  ribbon quads on the `smokePuff` shader.
- Cgame particle flood: 128 spawns per rendered frame while a
  visible-class entity is in the snapshot, hashed positions in
  the stress-room volume, downward velocity, 2 s life, same
  ring pool and billboard rendering as trail/explosion smoke.

## S3 pins

The spec left these ambiguous where C and Rust could diverge;
they are pinned in `spec.md` marked "S3 pin" and the Rust side
must match or the pin changes at merge, not either code
silently:

1. Turret trace is a point trace (zero mins/maxs), target x is
   the rail x; think order trace, angles, event; no stored
   trace state, hashed life/phase field 0, velocity zero.
2. Turret angle formulas and operation order
   (`atan2(dy, dx) * 180 / pi`,
   `-atan2(dz, sqrt(dx*dx + dy*dy)) * 180 / pi`, roll 0).
3. Beam lookup (eventParm-th turret-class entity in snapshot
   order, absent turret means no beam, sound still plays),
   64-entry ring, tick-ms birth, `[birth, birth + 100)` life,
   ribbon geometry (side from cross with view forward, fallback
   (0,0,1) under 0.001, half-width 2, modulate
   (255, 180, 80, 255), st assignment).
4. Zone 4 think order visible pool then thinker pool;
   visible bob/yaw from the absolute tick (entry jumps, no
   catch-up); thinkers resume frozen on entry.
5. Thinker per-tick order: xorshift step, accumulator gain,
   then staggered point trace (pass `ENTITYNUM_NONE`) adding
   its fraction.
6. Zone 4 emits no temp events and starts no sounds; the temp
   budget of 7 binds only inactive-zone emitters under
   `stress_all_zones_think`.
7. Particle flood spawn point (after the entity loop, so the
   checkpoint count excludes that frame's flood), hash seed
   and per-axis xorshift order, position ranges, velocity
   (0, 0, -32), life 2000 ms, size 16.

## Verification actually run

- `tools/gen_spec.py --check`: ok. `--self-test`: ok, mutated
  copies rejected.
- `verify.py --self-test`: pass, corrupted checksum rejected.
- `build.sh`: clean (known empty-declaration warnings only).
  `build-rust.py`: clean, four variant pk3s built.
- In-engine verify, c-c plus repeat, full OpenArena assets
  (`build/dist-full`: engine files plus `ioquake3-config.json`
  symlinked from a sibling dist, eight full baseoa pk3s
  symlinked, venv python): **STRESS VERIFY: pass**, repeat
  identical checkpoint lines and screenshots.

Checkpoint lines (c-c = repeat):

| tick | game hash | cgame entities | particles | cgame hash |
|---|---|---|---|---|
| 70 | `e48fc7c7` | 129 | 24 | `945ae33c` |
| 150 | `76f62142` | 80 | 48 | `da60b378` |
| 230 | `3e2214eb` | 40 | 1752 | `83538d68` |
| 310 | `a0572f0d` | 240 | 0 | `5cee959f` |
| 380 | `8683b0bf` | 240 | 2048 | `2712056c` |

Tick 230's 40 entities are 32 turrets plus 8 tracer temp
entities. Tick 310 particles are 0: the checkpoint print
precedes that frame's flood spawns and rocket-trail particles
have expired; by tick 380 the flood saturates the 2048 ring.
Final screenshot sha256 prefix `cb51553196ae30d0`, identical
between run and repeat.

Module sizes (reported, not gated): C game 21440 bytes (was
19688 at S2), C cgame 15752 (was 13060). Rust modules rebuilt
untouched at 211376 / 120684.

## Hash drift note

Game hashes at ticks 70/150/230 differ from the values in
`S2-REPORT.md`, even though zones 3-4 have not thought yet at
ticks 70/150 and turret hashed state is unchanged by thinking
at tick 230. Isolation run: the S2 c-c pk3 from the campaign
worktree, run through this same dist and harness, emits the
identical tick 70/150/230 game hashes (`e48fc7c7 76f62142
3e2214eb`) and cgame hashes at 230/310/380 matching
`S2-REPORT.md`, with cgame 70/150 differing. So the S3 code
did not move early state; something in the run environment
(engine dist or snapshot phase under parallel load) has drifted
since the S2 reconciliation run. Cross-variant comparison at
merge, in one environment, is the deciding evidence.

## Unverified

- Cross-variant parity: expected to mismatch until the Rust S3
  side lands and pins reconcile at merge.
- `stress_all_zones_think` zones 3-4 implemented per pins but
  not exercised in-engine (perf-ramp knob, never a parity
  configuration). In particular the budget-7 tracer drop under
  all-zones think with zone 4 active is unobserved.
- Dropped-event total is inside the game hash, not printed
  separately.
