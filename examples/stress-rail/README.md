# stress-rail

An on-rails stress-test example game for the idtech3-wasm engine,
in the push-cube mold: a CSS-video-stress-test-style rail ride
through five load zones (movers, bouncing grenades, rockets,
hitscan turrets, and a high-entity stress room), implemented twice
against one mechanical spec, once as a Rust guest on the QVM
libraries and once as a C guest on the generated headers under
q3lcc. Both run in the engine over OpenArena assets via
`fs_game=stressrail`, swapping only the guest modules, so frame
cost, module size, and state parity compare guest code quality and
nothing else.

Status: S1b movers, S2 grenades/rockets, and S3 turrets/stress
room landed in both guests, pins reconciled to one set in
`spec.md` (see `S2-REPORT.md`, `S3-REPORT.md`); think logic for
all five zones is implemented. Both guest scaffolds exist with the full dispatch
surface, spec-order entity allocation, cvar registration, the rail
rider, zone gating, xorshift32 RNG, and checkpoint checksums; the
four-variant pk3 matrix builds; the parity harness runs in-engine
against the full OpenArena assets. Movers (zone 0), grenades
(zone 1), and rockets (zone 2) think per spec in both guests, with
bounce/explosion/launch temp events, cgame rocket trails, dynamic
lights, and explosion smoke particles counted honestly in the
cgame checkpoint line. The qagame checkpoint checksum hashes every
pool at every checkpoint (S1b pin in `spec.md`), so frozen-zone
state, movers included, is parity-evidenced at the default
checkpoint ticks. S4a gated VM instrumentation landed (`vm_perfSeries`, see
spec.md S4 pin) and S4b measurement is complete: on the GCP
host, Rust guests cost 1.29x mean frame work (median 10 vs
7 ms), cgame-dominated, both sustain real time; see
`S4-REPORT.md`. S4 evidence includes a
side-by-side wall-clock recording of the C and Rust rail runs,
start-synced and labeled with an elapsed-time overlay, running
until both finish so playtime divergence is visible; it is perf
evidence attached to the campaign PR, not a parity gate and not
committed. S5 re-laid the zones as a right-angle staircase
(E/N/E/N/E) with per-zone color coding (blue/green/orange/
purple/yellow floors, wall bands, portal trim, HUD name) so
zone transitions read in the recording; segment lengths equal
the straight rail's spans, so checkpoint ticks are unchanged.
S4 numbers predate S5; S5 re-measured the primary pair with
per-zone median frame work/fps and re-recorded (v2). S6 fixed
the S5 corner-overlap sightline defect (next-zone geometry
visible through the open overlap corner; map layout, not a
renderer bug) by spacing zone centers 832 apart and joining
rooms with enclosed neutral-gray L corridors, zone-colored
upper walls, and wider tracer beams; counts, checkpoint ticks,
and gating are unchanged, the rail is tick-parameterized, and
the recording was re-made (v3). Evidence:
`S1-REPORT.md`, `S2-REPORT.md`, `S3-REPORT.md`,
`S4A-REPORT.md`, `S4-REPORT.md`, `S5-REPORT.md`,
`S6-REPORT.md`;
ceilings and map spikes: `S0-REPORT.md`. The contract is
`spec.md`; if the implementations disagree, the spec is fixed
first.

## Layout

- `spec.md` — the mechanical contract both implementations are
  written against.
- `spec.json` — shared constants, single source.
- `tools/gen_spec.py` — emits `generated/spec_constants.h` and
  `generated/spec_constants.rs` from `spec.json`; `--check` fails
  on drift, `--self-test` is the negative test.
- `generated/` — committed generated constants. Do not edit.
- `map/make-map.py` — authors the map by driving caulk over MCP;
  writes `map/stressrail.map` and `map/stressrail.caulk.json`,
  both committed. Map changes go through this script.
- `entities.json` — entity manifest for `info_stress_zone`.
- `scripts/stressrail.shader` — zone color shader definitions,
  shipped in every variant pk3 (no binary assets).
- `code/game/stress_game.c`, `code/cgame/stress_cgame.c` — C
  guests against the generated trap headers plus
  `generated/spec_constants.h`, compiled by q3lcc/q3asm.
- `code/build-qvms.sh` — builds the C QVMs (host tools cached
  under `build/tools/`).
- `../../guest/stress-game`, `../../guest/stress-cgame` — Rust
  guests on `qvm-runtime`, including the generated spec constants
  by path.
- `build.sh` — map + C guests to `build/stressrail/pak0.pk3`;
  stages into `dist/stressrail/` when `dist/baseoa` exists.
- `build-rust.py` — all four variant pk3s (`c-c`, `c-rust`,
  `rust-c`, `rust-rust`) under `build-rust/<variant>/pak0.pk3`;
  `--stage-dist` stages rust-rust into `dist/stressrail/`.
- `verify.py` — parity harness: headless engine, `fixedtime 50`,
  `harness_seed 1337`, full OpenArena assets, checkpoint checksum
  and screenshot comparison across variants plus a repeat run.
  `--self-test` is the negative test (corrupted checksum must be
  rejected) and needs no engine.

## Build and verify

From the repository root, the commands actually run for S1a:

```sh
python3 examples/stress-rail/tools/gen_spec.py --check
python3 examples/stress-rail/tools/gen_spec.py --self-test
cd examples/stress-rail && ./build.sh
cd examples/stress-rail && python3 build-rust.py
python3 examples/stress-rail/verify.py --self-test
```

In-engine parity needs an engine dist with the full fetched
OpenArena assets (never the minimal harness pack; spec asset
names are mostly absent there) whose `ioquake3-config.json` lists
`stressrail/pak0.pk3`, plus the harness venv python:

```sh
.venv/bin/python examples/stress-rail/verify.py \
  --dist dist --variants c-c,c-rust,rust-c,rust-rust
```

The game is single-client by design: run it with
`sv_maxclients 1` and `sv_fps 20`, `fs_game=stressrail`, then
`map stressrail`. The rail ride takes 380 ticks (19 seconds at
20 fps); checkpoint lines print to the console at ticks 70, 150,
230, 310, and 380.

Build outputs land in `build/` and `build-rust/` (gitignored).
No pk3, BSP, or asset is ever committed.
