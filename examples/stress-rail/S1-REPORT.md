# S1 report: S1a scaffold

S1a is the compiling-interface slice: both guest scaffolds, the
rail rider, zone gating, checkpoint checksums, the four-variant
build, and the parity harness. Zone think logic is stubbed at a
marked boundary in both implementations; S1b fills movers, S2
grenades/rockets, S3 turrets/stress room/effects, S4 measurement.

## What was built

- C guests: `code/game/stress_game.c` and
  `code/cgame/stress_cgame.c` against the generated trap headers
  plus `generated/spec_constants.h`, compiled by q3lcc/q3asm via
  `code/build-qvms.sh` (push-cube mold; `stddef.h` shims beside
  the sources, as in `examples/c-guest`).
- Rust guests: `guest/stress-game` and `guest/stress-cgame` on
  `qvm-runtime`, including the generated spec constants by path,
  built through `tools/build-guest.py` / wasm2qvm.
- Both scaffolds implement the same surface: full vmMain
  dispatch, cvar registration read once at init (including
  `stress_all_zones_think`, declared and read only; behavior lands
  with each zone), entity allocation in spec order (961 entities
  at defaults: player, movers, grenades, rockets, turrets,
  visible, thinkers, temp pool), initial pool state per the
  spec's initial-state pin, xorshift32 with spec consumption
  order, rail movement per the spec equation, zone link/unlink
  gating, temp/event pool plumbing with budget and dropped-event
  counter, checkpoint checksum emission, cgame media registration
  in spec order, snapshot rendering of known classes, event
  sounds, one-line HUD, and cgame checkpoint checksum plus
  screenshot command.
- Build pipeline: `build.sh` (map via push-cube `map2bsp.py`, C
  guests, pk3, stage into `dist/` when present) and
  `build-rust.py` (all four variant pk3s under `build-rust/`,
  `--stage-dist` for rust-rust). `stress-verify.cfg` ships inside
  every variant pk3 so the parity script execs under
  `fs_game=stressrail` without extra fetches.
- Parity harness: `verify.py`, headless engine via
  `harness/smoke.py`, `fixedtime 50`, `harness_seed 1337`, full
  OpenArena assets, idle usercmds, checkpoint line extraction and
  comparison across variants plus a repeat run, final checkpoint
  screenshot comparison, loud named diffs with nonzero exit.
  `--self-test` is the negative test: synthetic identical lines
  pass, a corrupted checksum is rejected with the named diff,
  and missing checkpoints are rejected.

## Module sizes (reported, never gated)

From `python3 build-rust.py` in `examples/stress-rail`:

| module | C | Rust |
|---|---|---|
| game | 15716 bytes | 174068 bytes |
| cgame | 10212 bytes | 99212 bytes |

Variant pk3s: c-c, c-rust, rust-c, rust-rust, each containing
`maps/stressrail.bsp`, `vm/qagame.qvm`, `vm/cgame.qvm`,
`stress-verify.cfg`, and `entities.json`.

## In-engine proof

This worktree has no `dist/` and no `.venv`, so the proof run
reused sibling worktrees read-only: engine files
(`ioquake3.html/js/wasm`, `index.html`, `rewrite-overlay.js`)
symlinked from `~/workspace/idtech3-rust-qvm-m4/dist`, full
OpenArena baseoa pk3s (`pak0`, `pak1-maps`, `pak2-players`,
`pak4-textures`, `pak5-TA`, `pak6-misc`, `pak6-patch085`,
`pak6-patch088`) symlinked from `~/workspace/idtech3-wasm/dist/
baseoa`, assembled under the gitignored
`examples/stress-rail/build/dist-full`, and the harness venv
python from `~/workspace/idtech3-wasm/.venv/bin/python`.
`verify.py` additionally assembles a dist overlay whose config
lists `stressrail/pak0.pk3` under baseoa, because the browser
shell only fetches a game directory named by the `fs_game` URL
parameter, which `smoke.py` does not set (observed in-engine as
"couldn't exec stress-verify.cfg" with the pk3 unfetched).

Command:

```sh
~/workspace/idtech3-wasm/.venv/bin/python \
  examples/stress-rail/verify.py \
  --dist examples/stress-rail/build/dist-full \
  --variants c-c,c-rust,rust-c,rust-rust
```

All four variants plus a rust-rust repeat complete the rail and
emit identical checkpoint lines. Game hashes by tick:
70 `2443d028`, 150 `9cce749c`, 230 `5e319263`, 310 `ef4f4420`,
380 `0142fcde`. Cgame hashes: 70 `06f63015` (128 entities),
150 `fa015415` (48), 230 `29d52e22` (32), 310 `db376c74` (240),
380 `db376c74` (240), particles 0 throughout (stub). The game
hashes also match an independent Python simulation of the spec
initial state, which is how the C quantization defect below was
isolated. The final checkpoint screenshot is byte-compared across
variants, with all five required present.

## Defects found by execution, fixed in spec and code

1. QVM float-to-int cast rounds to nearest in this engine, so
   the C guests' truncating-cast quantization double-rounded and
   their checkpoint hashes diverged from Rust (and from the spec
   simulation) on every pool with fractional origins or
   velocities, while integer-only turrets matched. The C guests
   now use the `floor`/`ceil` traps to get the exact integer
   first; the spec records the trap.
2. Engine level time can jump by more than one tick during
   loading under `fixedtime` (observed: tick 70 at level time
   3750 with init at 0 in the Rust variant), so deriving the
   cgame tick from `snapshot.serverTime` mislabels checkpoints
   by several ticks and the snapshot at a checkpoint tick shows
   the previous zone. Qagame now carries the tick in
   `playerState.stats[8]`; cgame reads it from the snapshot.
   The spec pin replaces the earlier server-time formula.
3. A `wait` in the parity cfg blocks the command buffer, so
   cgame's checkpoint `screenshotJPEG` commands queued until
   after the run and every shot captured the same final frame
   (HUD tick 454 in a shot named for tick 380), with only the
   last retrievable from MEMFS. The cfg no longer waits; the
   harness stops when the final checkpoint screenshot is
   written. Capture then executes a frame after issue, and that
   frame's tick varies by one between variants while the rail
   moves (HUD tick 70 vs 71 in the tick-70 shot), so the harness
   byte-compares the final checkpoint screenshot (rail clamped,
   scene static, HUD tick capped at run end) and requires the
   earlier shots present as artifacts.
4. Console notify text overlays checkpoint screenshots and its
   fade timing differs between runs, breaking byte identity.
   The harness sets `con_notifytime 0`.
5. `refdef.time` from server time shifted time-dependent shader
   effects between variants (the loading offset again), breaking
   final-screenshot byte identity. Cgame now derives shader time
   from the tick.

## Spec ambiguities pinned in S1a

Recorded in `spec.md` as "S1a pin": `sv_maxclients 1` allocation
base; half-open zone ranges with checkpoints belonging to the
zone being entered; checkpoint screenshot command; full-assets
verify decision; `stress_all_zones_think` semantics (perf-ramp
knob, never a parity configuration); solid/contents zero for
every stress entity; initial pool state and hashed-velocity
definition; thinker/player class tag 0; visible grid wrap
formula; total-count clamping shrinking pools from the last pool
backward; tick carried in `playerState.stats[8]`; quantization
cast trap. The measurement section also records the S4 evidence
requirements: side-by-side wall-clock C/Rust recording,
start-synced, labeled, elapsed overlay, running until both
finish with no time normalization, attached to the campaign PR
and not committed; and the thinking sparkline under each side
(guest instructions qagame+cgame stacked, trap servicing, engine
remainder; trap calls per second second trace; GPU excluded;
gated default-off engine instrumentation approved as an S4 slice
after S3). S1a builds nothing for either.

## Stubbed, by design

Zone think logic (`think_zone` in both qagames): movers trace
and move (S1b); grenade bounce, rocket flight, respawns on zone
entry, event emission (S2); turret hitscan, visible bob/yaw
advance, thinker stepping, particle flood (S3). Cgame: rocket
trails and dynamic lights (S2), explosion particles and tracer
beams (S2/S3), particle alive count returns 0 (S3).
`stress_all_zones_think` is declared and read; inactive-zone
thinking lands with each zone. Allocation counts and order,
initial state, RNG consumption, rail, gating, and checksum
format are real, since S1b parity depends on them.

## Warnings and notes

- The C build emits many `warning: empty declaration` lines from
  the generated shared-types header's `_Static_assert` shim under
  q3cpp. This is the known c-guest seam, not a failure; QVM
  magic and sizes verify in `code/build-qvms.sh`.
- The Rust build emits unused-constant warnings for spec
  constants the scaffold does not consume yet, and the known
  suspicious-runtime-symbol warnings for the generated
  `memset`/`memcpy` trap declarations.
- Nothing in S1a depends on the second hardening commit
  `6e4cefe`; the slice was finished on base `73b4319` as
  briefed, for the arbiter to rebase after audit.

## S1b notes (C side)

Zone 0 movers implemented in the C qagame per spec: phase advance,
triangle-wave origin, one `MASK_SOLID` trace per mover per tick
(previous origin to new origin, pass self), trace fraction
quantized to 1/256 in checksum state, yaw from advanced phase,
relink while linked, unlinked think under
`stress_all_zones_think`. Zones 1-4 remain stubbed. C module sizes
after S1b: game 16448 bytes, cgame 10232 bytes (reported, never
gated).

Defect found by execution: the C guests computed the active zone
with a float-to-int cast, which rounds to nearest in this engine,
so zones switched at zone midpoints (x >= 0 for zone 1) instead
of dividers. A slow-rail run (`stress_rail_speed 128`, checkpoint
tick 70 still in zone 0) exposed it; both C guests now use the
`floor` trap, pinned in spec.md as an S1b pin. The same run is
the in-engine mover evidence: tick 70 zone 0, 64 movers in the
snapshot, game hash `db6db29e`, cgame hash `870e1058`, movers
visible in the checkpoint screenshot. It is a perf-ramp knob
configuration, not a parity configuration.

Default-speed c-c verify passes with checkpoint hashes unchanged
from S1a (game `2443d028 9cce749c 5e319263 ef4f4420 0142fcde`,
cgame `06f63015 fa015415 29d52e22 db376c74 db376c74`). That is
expected under the spec as written, and it is a coverage gap
worth arbiter attention: the first checkpoint (tick 70) belongs
to zone 1, and the checksum covers only the active zone pool, so
mover state is in no default checkpoint hash and no byte-compared
screenshot. Mover parity between the C and Rust sides is therefore
not evidenced by the default parity run; the slow-rail
configuration above (or a zone-0 checkpoint) would evidence it.
Other variants mismatch until the Rust movers land; expected.

## S1b fix: checkpoint hash covers all pools

The coverage gap flagged at the end of the C-side notes above was
found independently by both S1b executors: the qagame checkpoint
checksum covered only the player and the active zone pool, and
every checkpoint tick (70/150/230/310/380) belongs to zones 1-4,
so zone 0 mover state was never hashed and mover parity was
unevidenced by the default parity run. Arbiter decision, pinned
in `spec.md` as an S1b pin: hash all pools at every checkpoint,
in allocation order (pools 0-5; zone 4 splits into visible and
thinker pools), same per-entity field order and quantization as
before. Frozen zones cannot drift silently, and S2/S3 zones get
the same protection as their think logic lands. The cgame
checksum is unchanged, snapshot-bound by design.

Implemented identically in both qagames
(`code/game/stress_game.c`, `guest/stress-game/src/lib.rs`).
Verified by execution: `gen_spec.py --check` and `--self-test`,
`verify.py --self-test`, `build.sh`, `build-rust.py`, then the
full in-engine four-variant verify plus rust-rust repeat against
`build/dist-full` (full OpenArena assets, harness venv python).
All four variants and the repeat emit identical new game hashes:
70 `274298b2`, 150 `1a0940c5`, 230 `602c4910`, 310 `efa85d24`,
380 `b57c706e`. Cgame hashes are unchanged from S1a:
`06f63015 fa015415 29d52e22 db376c74 db376c74`. Checkpoint
screenshots byte-compare as before. Module sizes after the fix
(reported, never gated): game 16240 bytes C versus 181260 Rust;
cgame 10232 versus 99352.

Negative evidence that the new hash actually covers movers: a
c-c run with `stress_all_zones_think 1`, which keeps movers
thinking unlinked after the rail leaves zone 0, so mover state
at every checkpoint differs from the frozen default while the
snapshot (and therefore the cgame hash) does not. Game hashes
moved at every tick: 70 `ebba4f25`, 150 `3a2ff62a`,
230 `4f261078`, 310 `9daaa398`, 380 `9c335eec`; cgame hashes
identical to the default run. Under the old active-pool-only
hash this run's game hashes would have matched the default,
since movers belong to no checkpoint's active pool.
