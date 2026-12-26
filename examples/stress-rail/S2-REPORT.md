# S2 report: grenades and rockets (C side)

S2 fills zones 1-2 in the C guests. The Rust side implements the
same spec in parallel; cross-variant parity is the merge gate and
is not claimed here.

## What was built

- Qagame (`code/game/stress_game.c`): grenade gravity, segment
  trace, reflection plus tangential friction, bounce events above
  impact speed 150, explosion on life expiry; rocket flight,
  impact/expiry explosion, launch events; zone-entry respawn and
  next-tick expiry respawn for both pools; `stress_all_zones_think`
  stacking for zones 1-2 (unlinked think, events emitted, budget
  keyed to the active zone). Spawn equations are shared between
  init (staggered life, no launch), entry respawn, and expiry
  respawn (full life), so RNG draw order is defined in one place.
- Cgame (`code/cgame/stress_cgame.c`): rocket smoke trails (one
  particle per rocket per rendered frame, life 20 ticks) and
  dynamic lights (intensity 128, color 1.0/0.6/0.3), explosion
  bursts of 24 smoke particles, a 1024-entry ring particle pool
  whose alive count prints in the checkpoint line, event handling
  once per snapshot (not per rendered frame), at most 8 event
  sounds per snapshot, and snapshot walking (every snapshot since
  the last draw, not just the latest).

## Spec ambiguities pinned in S2

Recorded in `spec.md` as "S2 pin": zone-entry respawn at the
transition before that tick's think, full life, rockets launch on
every non-init spawn (48 entry launches against the 32 temp
budget, 16 drops counted); expiry respawn at step 4 of the
following tick, dead projectiles frozen/linked and hashed at
final origin/velocity with life 0, respawned projectiles think
starting the following tick; rocket impact sets life 0 with no
second decrement/explosion; bounce precedes a same-tick expiry
explosion; eventParm assignments; trace results used as returned
at fraction 0; zone/respawn ordering under
`stress_all_zones_think` (active first, inactive ascending);
cgame particle pool scheme (ring size, birth/life in ticks,
trail/explosion parameters, hash-derived explosion velocity,
frame-count definition, checkpoint counting point, smoke shader
registration order, alpha, sound cap).

## Defect found by execution: checkpoint snapshot cadence

The first in-engine run lost the tick-150 cgame checkpoint.
Diagnosis with a temporary per-snapshot print showed snapshot
ticks 142, 145, 147, 149, 151 around the checkpoint: snapshot
cadence is about 10 Hz and its phase skipped tick 150 entirely,
so no tick-150 snapshot ever reached cgame. The parity cfg now
sets `snaps 40`, `cl_maxpackets 125`, `rate 90000`, and
`sv_lanForceRate 1`, and cgame walks every snapshot since the
last draw, but neither restored exact-tick delivery. The spec
therefore pins cgame checkpoint emission at the first snapshot
at or after the checkpoint tick, labeled with the checkpoint
tick, hash/entities/particles from that snapshot; qagame
emission stays exact-tick. In the passing run the tick-150
cgame line comes from the tick-151 snapshot (60 entities:
48 rockets plus 12 temp events).

## Verification actually run

- `tools/gen_spec.py --check` ok; `--self-test` ok.
- `verify.py --self-test` pass (corrupted checksum rejected).
- `build.sh` clean (known empty-declaration warnings only);
  `build-rust.py` clean, four variant pk3s.
- In-engine verify, c-c plus repeat, full OpenArena assets
  (`build/dist-full` assembled per S1-REPORT.md, including the
  `ioquake3-config.json` symlink; harness venv python):
  **STRESS VERIFY: pass**, repeat identical including all five
  checkpoint screenshots byte-identical between run and repeat.

Checkpoint lines (c-c and repeat identical):

| tick | game hash | cgame entities | particles | cgame hash |
|---|---|---|---|---|
| 70 | `c92058eb` | 128 | 0 | `fd9abe54` |
| 150 | `ef9a228e` | 60 | 768 | `70017ce7` |
| 230 | `b41776ce` | 32 | 1024 | `29d52e22` |
| 310 | `1d41e052` | 240 | 0 | `db376c74` |
| 380 | `978605cc` | 240 | 0 | `db376c74` |

Particle count saturates the 1024 pool by tick 230 (trails plus
explosion bursts); that is pool behavior, reported as observed.
One verify attempt was OOM-killed by the host before completion;
the retry above is the passing evidence.

## Module sizes (reported, never gated)

C game 19668 bytes (was 16240 at S1b fix), C cgame 12548 bytes
(was 10232).

## Unverified

- Cross-variant parity: expected to mismatch until the Rust S2
  side lands and pins are reconciled at merge.
- `stress_all_zones_think` zone 1-2 behavior is implemented per
  pin but not exercised in-engine in this slice.
- Dropped-event total is inside the game hash but not printed
  separately; the 16 entry-launch drops are inferred from the
  budget arithmetic, not directly observed.
