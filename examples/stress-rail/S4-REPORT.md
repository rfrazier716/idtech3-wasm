# S4 report: measurement, recording, final ledger

Status: S4b complete on `stress-rail-campaign` at `334843e`
plus this slice. All reported numbers and the recording come
from the GCP measurement host (`instance-20261221-044228`,
n2-highcpu-8, Firefox + llvmpipe software GL, xvfb), engine
built on-host from the branch (`ioquake3.wasm` 3,300,409
bytes, sha256 `36aea6ce120f2695...`), guest pk3s built
on-host, full OpenArena assets. Software-GL caveat: absolute
frame times are host-specific; ratios and instruction counts
transfer. Rasterization sits in engine remainder.

## Protocol

Wall-clock rail runs, no `fixedtime`, `sv_fps 20`,
`stress_seed 1337`, 800x600, renderer features off as in
`verify.py`. No `harness_seed`: it enables a 50 ms/frame
virtual clock (`common.c`), which fakes playtime; a first
schedule with it set was discarded for exactly that reason.
Frame work is the `vm_perfSeries` series (`wall_ms` measured
after pacing, so it is work per frame, not vsync interval);
analysis window is checkpoint tick 70 to tick 380 arrivals.
Interleaved randomized pairs, seed pinned in
`tools/perf_schedule.py`: 5 primary pairs c-c vs rust-rust
(gate on), 5 runs each diagonal, 3 gate on/off overhead
pairs per primary variant. 32 runs, all rc=0, checkpoint
hashes identical to the S3 table in every run.

## Results (median of per-run values, tick 70-380 window)

| variant | frame work median | mean | p95 | p99 | guest med | trap med | engine med | frames |
|---|---|---|---|---|---|---|---|---|
| c-c | 7 ms | 12.75 ms | 44 ms | 52 ms | 3 ms | 2 ms | 2 ms | 840 |
| rust-rust | 10 ms | 16.43 ms | 50 ms | 57 ms | 7 ms | 2 ms | 2 ms | 786 |
| c-rust | 10 ms | 15.82 ms | 49 ms | 56 ms | 7 ms | 2 ms | 1 ms | 801 |
| rust-c | 7 ms | 13.31 ms | 46 ms | 54 ms | 3 ms | 2 ms | 2 ms | 821 |

Paired primary ratios (rust/c): median frame work 1.43x in
all five pairs (7 vs 10 ms; whole-millisecond clock
quantization makes the median coarse), mean frame work
1.28-1.30x per pair. Jitter (p95-p50) is ~36-40 ms on both
sides and is zone-shape, not noise: zones 2 and 4 frames
cost 24-45 ms median while zones 1 and 3 cost 4-14 ms.
A/A spread: per-run mean frame work max/min 1.015 (c-c) and
1.006 (rust-rust), so the 1.29x mean ratio is far outside
the noise floor. Elapsed tick 70 to 380 is 15.51 s on both
sides: both sustain real time, so playtime does not diverge;
the cost shows up as frame work and fewer rendered frames
(786 vs 840), not as a slower rail.

Attribution from the diagonals: cgame dominates. Swapping
only cgame to Rust (c-rust) costs +3.07 ms mean frame work;
swapping only qagame (rust-c) costs +0.56 ms. Guest
instruction totals over the window (one primary run):
qagame 62.0M (C) vs 111.7M (Rust), 1.80x; cgame 646M vs
909M, 1.41x. Trap dispatches run the other way: 1.41M (C)
vs 0.97M (Rust), and trap servicing sums 2.69 s vs 2.20 s,
so the Rust guests call fewer, fatter traps. Engine
remainder sums are equal within noise (1.99 s vs 1.89 s),
as designed: identical scene, identical renderer.

Zone segments (primary pooled, median frame work):
zone 1 movers 7 vs 9 ms, zone 2 rockets 41 vs 43 ms,
zone 3 turrets 4 vs 9 ms, zone 4 stress room 24 vs 28 ms.
The turret zone is where Rust guest cost is most exposed
(guest median 2 vs 6 ms, cgame instructions 0.32M vs
0.74M per frame mean); rockets are trap/renderer-bound and
nearly equal.

Gate overhead: elapsed tick 70-380 gate-on vs gate-off
ratios 0.998-1.002 across six pairs, i.e. no measurable
playtime cost. That does not isolate counted-loop frame-work
overhead, because gate-off emits no series and both sides
sustain real time; the overhead claim is bounded to
"below elapsed-time resolution", with gate-off cost by
construction in `S4A-REPORT.md`.

## Recording

Side-by-side wall-clock recording (Ryan requirement):
C left, Rust right, start-synced at game-init, labeled,
elapsed overlay, sparkline under each side (guest
qagame/cgame stacked by instruction share, trap servicing,
engine remainder, trap calls/sec trace; millisecond bands
smoothed over 15 frames per the S4 pin). Duration 20.8 s;
finish times from game-init: C 18.83 s, Rust 18.79 s,
i.e. no visible lag, consistent with the elapsed numbers
above. The sparkline is where the difference lives: Rust
guest band is visibly taller in zones 1, 3, and 4. Video is
attached to PR #43, not committed. HUD tick differs by one
frame between sides at equal elapsed (301 vs 300 at 12 s),
the known capture/snapshot phase effect, not state
divergence; checkpoint hashes in both recording runs match
the S3 table.

## Sizes: where the bytes go

Reported, never gated. QVM totals: qagame C 21,652 vs Rust
232,760 (10.7x); cgame C 15,536 vs Rust 139,528 (9.0x).
Header census: instruction counts 6,937 vs 75,523 qagame
(10.9x) and 4,846 vs 44,914 cgame (9.3x), at the same
~3.0 bytes/instruction on both sides; data segments are
small (100-2,852 bytes). So the ratio is code expansion,
not data or runtime tables. The Rust wasm intermediates are
33,912 bytes (game) and 19,813 bytes (cgame): wasm2qvm
expansion is ~6.9x/7.0x by bytes. In the generated asm,
72% of instructions are slot traffic (ADDRL 27,388,
INDIRI4 16,000, ASGNI4 13,587 of 79,352 lines, game),
the naive slot lowering the Neon review flagged; one
inlined proc is 64% of game code and `__qvm_vmMain` 62% of
cgame. Source sizes are comparable (1,273 vs 1,276 lines
game, 962 vs 935 cgame). Conclusion: the size ratio is a
translator property (operand-stack slot traffic, no
top-of-stack caching), not a Rust-source or runtime-floor
property; the same mechanism explains guest instruction
counts above (1.4-1.8x executed, less than static 9-11x
because hot loops are a subset).

## Parity summary

Four-variant fixedtime parity at S3 (`063ac64`): identical
game/cgame checkpoint lines and byte-identical screenshots,
hashes in `S3-REPORT.md`, re-confirmed gate-off and gate-on
in S4a and by checkpoint lines in all 32 S4b runs.

## Defects ledger

- S2 parity-report anomaly (flagged in `S3-REPORT.md`,
  still unexplained): the S2 reconciliation reported
  four-variant agreement, but the Rust respawn-timing defect
  it should have caught predates S3. Current parity evidence
  does not depend on that run.
- Virtual-clock trap found in S4b: `harness_seed` enables a
  50 ms/frame virtual clock; first perf schedule discarded,
  runner fixed and documented in `tools/perf_run.py`.
- Whole-millisecond clock quantization in headless Firefox:
  median frame work is coarse (7 vs 10 ms); means and
  instruction counts carry the precise signal.
- Carried unverified items: `stress_all_zones_think` zones
  3-4 not exercised in-engine; dropped-event total inside
  the game hash only; Python spec simulation not re-run
  against S3 state; counted-loop overhead not isolated
  (above); PC/real-GPU confirmation of absolute frame cost
  not done, ratios and instruction counts are the claim.

## Tools

`tools/perf_run.py` (one wall-clock run, timestamped console,
optional page video) and `tools/perf_schedule.py`
(interleaved schedule) are committed with this report.
Raw run JSON and videos stay out of the repo.
