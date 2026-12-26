# S2 report: grenades and rockets (both guests, pins reconciled)

S2 fills zones 1-2 in both guests, implemented independently
against `spec.md` (C and Rust executors in parallel, neither
reading the other's guest code). The two sides pinned divergent
choices where the spec was ambiguous; this report records the
reconciliation to the single pin set now in `spec.md` and the
four-variant parity evidence.

## What was built

- Qagames (`code/game/stress_game.c`, `guest/stress-game`):
  grenade gravity, segment trace, reflection plus tangential
  friction, bounce events above impact speed 150, explosion on
  life expiry; rocket flight, impact/expiry explosion, launch
  events; zone-entry respawn and next-tick expiry respawn for
  both pools; `stress_all_zones_think` stacking for zones 1-2
  (unlinked think, events emitted, temp budget keyed to the
  active zone). Spawn equations are shared between init and
  zone-entry respawn (staggered life; launch event on entry for
  rockets only) and expiry respawn (full life), so RNG draw
  order is defined in one place per guest.
- Cgames (`code/cgame/stress_cgame.c`, `guest/stress-cgame`):
  rocket smoke trails (one particle per rocket per rendered
  frame, life 1000 ms, size 12) and dynamic lights (intensity
  128, color 1.0/0.6/0.3), explosion bursts of 24 smoke
  particles (life 500 ms, size 16), one ring particle pool of
  capacity `clamp(stress_particles, 0, 2048)` whose alive count
  prints in the checkpoint line, event handling once per
  snapshot walking every snapshot since the last draw, uncapped
  event sounds in snapshot order, billboard smoke quads with
  alpha fading linearly over life.

## Divergences found at merge and how each settled

The independent pins agreed on expiry respawn shape (step 4 of
the following tick, full life, dead projectiles frozen and
hashed at final origin/velocity with life 0, respawned
projectiles think starting the following tick), bounce before
same-tick expiry explosion, eventParm assignments (bounce and
launch 0, explosion pool index), and trace results used as
returned at fraction 0. They diverged on:

- Zone-entry respawn life: C pinned full life, Rust staggered
  as at init. Settled staggered; C game changed.
- `stress_all_zones_think` zone order: C pinned active zone
  first then inactive ascending, Rust ascending. Settled
  ascending for think and step-4 respawn pools; C game
  changed. The temp budget keyed to the active zone (C pin)
  stands in both.
- Cgame particles: C pinned a 1024-entry pool, birth/life in
  ticks, trail life 20 ticks radius 8, explosion life 20 ticks
  with a different velocity hash, sprite rendering at fixed
  alpha, and an 8-sound-per-snapshot cap. Rust pinned the
  scheme described above. Settled on the Rust scheme wholesale,
  including dropping the sound cap (sounds uncapped, snapshot
  order); C cgame rewritten to it, including billboard polys
  (alpha via the floor trap, since the QVM float-to-int cast
  rounds to nearest where Rust truncates).
- Snapshot cadence (defect below): C pinned the parity cfg
  snapshot settings, snapshot walking, and at-or-after cgame
  checkpoint emission; Rust had exact-tick emission and
  latest-snapshot-only fetch. Settled on the C pins; Rust
  cgame changed to walk snapshots and emit at-or-after,
  labeled with the checkpoint tick. Qagame emission stays
  exact-tick in both.

## Defect found by execution: checkpoint snapshot cadence

The first C in-engine run lost the tick-150 cgame checkpoint.
Diagnosis with a temporary per-snapshot print showed snapshot
ticks 142, 145, 147, 149, 151 around the checkpoint: snapshot
cadence is about 10 Hz and its phase skipped tick 150 entirely,
so no tick-150 snapshot ever reached cgame. The parity cfg now
sets `snaps 40`, `cl_maxpackets 125`, `rate 90000`, and
`sv_lanForceRate 1`, and both cgams walk every snapshot since
the last draw, but neither restored exact-tick delivery. The
spec therefore pins cgame checkpoint emission at the first
snapshot at or after the checkpoint tick, labeled with the
checkpoint tick, hash/entities/particles from that snapshot;
qagame emission stays exact-tick.

## Verification actually run

- `tools/gen_spec.py --check` ok; `--self-test` ok.
- `verify.py --self-test` pass (corrupted checksum rejected).
- `build.sh` clean (known empty-declaration warnings only);
  `build-rust.py` clean, four variant pk3s.
- In-engine verify, all four variants (c-c, c-rust, rust-c,
  rust-rust) plus rust-rust repeat, full OpenArena assets
  (`build/dist-full`, engine and baseoa symlinked, harness venv
  python): **STRESS VERIFY: pass**, exit 0. All five runs emit
  identical game and cgame checkpoint lines. Screenshots: the
  tick-310 and tick-380 shots are byte-identical across all
  variants and the repeat; the tick-70/150/230 shots split by
  qagame side (c-c and c-rust identical to each other, rust-c,
  rust-rust, and the repeat identical to each other, the two
  groups differing). That is the known capture-frame effect
  from S1: screenshot capture executes a frame after issue and
  that frame's tick varies by one between variants while the
  rail moves, so HUD tick and particle ages differ in the
  shot even though checkpoint state is identical. The harness
  byte-compares the final shot and requires the earlier ones
  present; the split is ledgered here, not hidden.
- `tools/sanity.py --quick` clean; `tools/check-no-assets.sh
  --staged` ok. No assets committed.

Checkpoint lines (identical in all four variants and repeat):

| tick | game hash | cgame entities | particles | cgame hash |
|---|---|---|---|---|
| 70 | `bd8811af` | 129 | 24 | `e7f6b3c2` |
| 150 | `c03bb404` | 80 | 48 | `5e196fa3` |
| 230 | `82a98fbb` | 32 | 2048 | `29d52e22` |
| 310 | `280d85e7` | 240 | 0 | `db376c74` |
| 380 | `bbfc1655` | 240 | 0 | `db376c74` |

Final screenshot sha256 prefix `6f95af53486ae4e4`, unchanged
from S1 (zone 4 still stubbed, no particles there yet). At
tick 150 the snapshot carries 80 entities (48 rockets, the
player, 31 temp entities): the 32 temp budget saturates
against the 48 entry launches, so the dropped-event counter
inside the game hash is genuinely exercised. Particle count
saturates the 2048 ring by tick 230 (trail spawns per rendered
frame plus explosion bursts), so that count is honest but
weakly discriminating; the tick-70/150 counts (24/48) do
discriminate, and the game hash remains the strong check.

## Module sizes (reported, never gated)

C game 19688 bytes (was 16240 at the S1b fix), C cgame 13060
(was 10232; the reconciled particle scheme and billboard polys
account for the growth over the pre-reconciliation 12548).
Rust game 211376 (was 181260), Rust cgame 120684 (was 99352;
snapshot walking and at-or-after emission added 420 over the
pre-reconciliation 120264).

## Unverified

- `stress_all_zones_think` zone 1-2 behavior is implemented
  per the reconciled pins (ascending order, budget keyed to
  the active zone) but not exercised in-engine in this slice;
  it is a perf-ramp knob, never a parity configuration.
- Dropped-event total is inside the game hash but not printed
  separately; entry-launch drops are inferred from the budget
  arithmetic and the tick-150 snapshot composition, not
  directly observed.
- The independent Python spec simulation from S1a was not
  re-run against S2 state; parity rests on four-variant
  agreement plus the repeat.
