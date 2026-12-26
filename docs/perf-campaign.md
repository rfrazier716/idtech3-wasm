# Perf campaign

Long-running optimization campaign for idtech3-wasm, started
2026-12-25 after the renderer cutover (PR #8) changed the perf
picture. This doc is the campaign contract: shape, measurement
protocol, ranked backlog, collision notes, and the attempts
ledger. Tool usage lives in docs/perf.md.

## Shape

- **Any hot path in the product is fair game.** The campaign is
  not scoped to the renderer or to rewrite-campaign territory:
  server tick, snapshot building, prediction, netcode, filesystem,
  QVM execution, the game-module interface, botlib-adjacent costs,
  startup and load paths, and harness/tooling hot paths where they
  gate iteration speed. Candidates rank by measured cost and
  expected mechanism, wherever the cost lives.
- **One PR per fix.** Every fix lands as its own PR for review and
  merge, carrying its before-and-after quantification.
- **One bounded execution per attempt.** Each optimization attempt
  is a single executor run that ends in a verdict, keep or
  discard, with the numbers recorded either way. A flat or failed
  attempt is not ground on; a retry is a new attempt with a new
  hypothesis.
- **Requirements are a hard gate, not a tradeoff.** Behavior is
  the contract: corpus goldens, renderer scenes, checks, and CI
  stay green or the fix does not land. No optimization loosens a
  check or changes behavior disguised as perf. Measurement-harness
  changes prove they tighten or faithfully restore behavior, with
  negative-test evidence; a faster number from a weaker
  measurement is fraud, not perf.
- **Negative results are recorded**, in the ledger below with
  their numbers, not merged on hope and not silently dropped.
- **Wasm size is reported, never gated** (2026-12-24 decision).
  Every PR records its size delta; nothing blocks on it until
  Phase 9.
- **Execution runs on the remote GCP host**, not a loaded dev VM:
  measurement numbers taken under contention are marked contended
  or not taken. Load and co-tenant processes are recorded with
  every floor/overhead measurement.

## Measurement protocol

- **Baseline is the parent commit**, not the C build. A fix claims
  a before-and-after within the rewrite; the C ratio is rechecked
  only periodically against the 2026-12-23 reference (800x600
  Rust/C fps 0.927, 1920x1080 0.985, real GPU, headed Firefox).
- **Interleaved randomized pairs** (tools/perf.py): candidate and
  baseline alternate in shuffled order so drift hits both alike.
  Report ratios with raw run values and paired 95% CIs, never a
  single cherry-picked run.
- **Resolutions:** 800x600 primary (CPU submission cost is visible
  there; the 2026-12-23 gap was 1.41 ms/frame), 1920x1080 as a
  regression guard (gap 0.54 ms, mostly GPU-bound).
- **Frame metrics:** median frame time is primary. p95/p99 frame
  time, jitter (p99 - p50 spread), and hitch rate (fraction of
  frames over twice the median) are reported pooled across pairs
  and act as a guardrail on every attempt. Per-frame times are
  captured in-engine behind the `r_perfCounters` gate; timedemo
  is uncapped, so they measure work per frame, not vsync pacing
  (docs/perf.md). Server tick time gets the same tail treatment.
- **Host proxy honesty:** headless-host numbers are software-GL
  (llvmpipe) CPU-rasterizer throughput. Direction transfers to
  real GPUs, magnitude does not. Real-GPU confirmation is batched
  on a desktop machine, not per attempt.
- **A/A noise floor first.** Same build both sides, interleaved,
  establishes how large a delta must be to count as real on each
  metric, before any fix is judged against it. Rerun after any
  transition that moves absolute numbers (Emscripten removal, host
  change).

### Keep thresholds

An attempt keeps only if one of these holds, with the correctness
gate green:

1. Median frame time (or the native metric of the hot path)
   improves at least 1.5% with the paired CI excluding zero; or
2. The targeted counter drops at least 20% with no frame-time
   regression beyond the A/A noise floor (mechanism-proven fixes
   whose frame effect is below resolution); or
3. p99 frame time or hitch rate improves beyond the A/A floor
   with the median not regressing (hitch-targeting fixes).

Symmetrically, a median win that degrades p99/jitter beyond the
noise floor does not merge until the tail regression is
explained. Anything else is a negative result: ledger row,
branch preserved, no PR.

## Ranked backlog

Renderer items rank first only because they are the area already
quantified (PR #9 host counters, software GL, 800x600,
demo088-test1: draws/indices identical to C, state changes 4x
lower, uniform sets 1369.4/frame vs C 321.4, VAO+buffer binds
439/frame vs 40, texture binds 71.2 vs 59.4). A hot-path census
after Attempt 0 measures the rest on native metrics and re-ranks
by measured share.

1. **Uniform-set deduplication.** Cache last-set values per
   program, upload only what changed (10.8 sets/draw vs C 2.5).
   Measured by uniform sets/frame (target toward ~350) plus
   interleaved frame time. UBO redesign only if dedup leaves a
   measured remainder.
2. **VAO/buffer bind churn.** Persistent VAOs for static
   geometry, ring-buffer path for streaming vertices. Measured
   by VAO+buffer binds/frame (439 toward C's 40) plus frame time.
3. **Buffer-upload bytes.** Instrument and publish bytes/frame
   first, then orphaning/double-buffering if bytes justify it.
4. **Texture-bind caching.** Last-bound texture per unit
   (71.2 vs 59.4). Standalone only if still visible after 1-3.
5. **Per-frame allocations in rust/render.** Scratch-buffer reuse
   in scene/batch building. Measured by an allocation counter
   behind the same gate, plus profile stacks.
6. **Per-frame lookup cost** (material catalog, program
   selection). Profile-guided only: enters the queue when a stack
   sample names it, not on suspicion.
7. **Hot-path census areas**, each measured on its native metric
   before candidates rank: server tick (ms/tick, ticks/sec on
   aggressor and bot matches), snapshot/delta encode (us and
   bytes per snapshot), prediction/client frame cost, QVM
   execution and trap-crossing share, filesystem/pak/map load
   and time-to-first-frame, sound mixing, harness/corpus wall
   time.

## Collision notes

Collisions are named per candidate and sequenced with the owning
campaign, never handled by excluding territory:

- **Botlib campaign:** fixes inside botlib or the shared script
  crate sequence so they cannot contaminate the mixed-lib
  statistical evaluation.
- **7.2 client/network:** client/snapshot/prediction candidates
  rebase over that campaign's churn; its merge triggers a
  re-baseline note here, not a redo of merged fixes.
- **Emscripten removal:** uniform sets and binds cross the
  wasm-to-JS boundary, so the hand-written host will move
  absolute numbers; parent-relative baselines survive by
  construction, and the A/A floor plus C-ratio sanity rerun after
  the flip. Optimize above the `Gpu` trait so work survives the
  host swap; optimizing Emscripten glue that campaign deletes is
  deprioritized as likely waste unless cheap with payoff before
  deletion.

## Attempts ledger

| # | Date | Hypothesis | Verdict | Numbers |
|---|------|-----------|---------|---------|
| 0 | 2026-12-25 | Measurement foundation: rebase PR #9 onto main, gate counters/marks behind `r_perfCounters` (default off), in-engine per-frame capture with p50/p95/p99/jitter/hitch reporting, A/A noise floor | foundation landed in PR #9, awaiting merge | A/A median ratio 0.997 (pairs 1-6: 0.995-0.999, pair 7 contended); gate overhead undetectable, paired ratio 0.983 +/- 0.036 contended; evidence below |

| 2 | 2026-12-25 | Client-host answer path: move owned step actions instead of cloning per trap, snapshot/download payloads straight into the arena, in-place action rotation, configstring generation counter replacing the 1024-entry table compare per answer | PR, measured improvement | 7 interleaved pairs vs parent main, demo088-test1 800x600 software GL: median fps ratio 1.076, p50 ratio 0.929, p99 ratio 0.911, jitter ratio 0.883, paired -3.72 +/- 0.21 ms/frame; clone/alloc elimination alone was -0.68 +/- 0.20 ms/frame, the generation counter the rest |
| 3 | 2026-12-26 | Uniform-set deduplication: per-program last-set uniform shadow in Device above the Gpu trait, bit-pattern compare, retained across program switches, cleared on shutdown | PR, measured improvement | 7 interleaved pairs vs parent main, demo088-test1 800x600 software GL, counters gate on: uniforms/frame 2292.5 to 520.0 (-77%), median fps ratio 1.032, p50 ratio 0.981, p99 ratio 1.000, paired -1.49 +/- 0.20 ms/frame |
| 4 | 2026-12-26 | VAO/buffer bind churn: bind shadow in Device above the Gpu trait (bound VAO, global ARRAY_BUFFER, stream VAO element association), cleared on shutdown; the single dynamic stream was rebinding its VAO and both buffers on every upload and its VAO on every draw | PR, measured improvement | 7 interleaved pairs vs parent main, demo088-test1 800x600 software GL, counters gate on: vao/frame 381.4 to 0.0, bufbind/frame 342.1 to 0.0, paired +0.00 +/- 0.41 ms/frame, fps ratio median 0.998 mean 1.000 +/- 0.009, p50 ratio 1.000, p99 ratio median 1.025 (inside A/A floor) |
| 5 | 2026-12-26 | Buffer-upload bytes: reduced 56-byte vertex layout (tangent/light-direction dropped, only the lit program reads them) on a second dynamic stream for batches with no lit pass; 2D, sky, and instant quads reduced | PR, measured improvement | 7 interleaved pairs vs parent main, demo088-test1 800x600 software GL, counters gate on: bufbytes/frame 936983 to 870126 (-7.1%, most vertices are in lit batches), paired -1.17 +/- 0.15 ms/frame, fps ratio median 1.024, p50 ratio 0.940, p99 ratio median 1.000; typed f32/u16 upload without per-float serialization was measured first and flat (+0.01 +/- 0.33 ms/frame), not stacked |
| 6 | 2026-12-26 | Answer-path mirror generation counters, second pass (Neon sweep candidate, validated by Muse): snapshot payload, browser-server mirror, and download cvars re-emitted to C only on generation/value change instead of every trap answer; cgame trap argv/effects allocation elimination | PR, measured improvement | 7 interleaved pairs vs parent c27ed2d, demo088-test1 800x600 software GL, counters gate on, load 0.96 at start: paired -5.24 +/- 0.20 ms/frame, fps ratio median 1.139, p50 ratio median 0.946, p99 ratio median 0.853, jitter ratio median 0.784, pooled p99 75 to 65 ms, hitch 1.18% to 0.32%; renderer counters unchanged; seeded playback compare 0 ledger differences, 20/20 screenshots identical |
| 7 | 2026-12-26 | Index-buffer cache: uploaded index buffers cached in Device by exact index content (hash picks candidates, equality verified, round-robin eviction past 384, shutdown deletes), so repeat batches bind instead of re-uploading indices; answer remainder pivoted away from because its body sits in the Neon candidate's files, render_view/upload was next ranked | PR, measured improvement | 7 interleaved pairs vs parent main c27ed2d, demo088-test1 800x600 software GL, counters gate on, quiet rerun: paired -11.93 +/- 0.21 ms/frame, fps ratio median 1.344, p50 ratio median 0.787, p99 ratio median 0.732, jitter ratio median 0.657; bufup/frame 342.1 to 177.7, bufbind/frame 4.5 to 70.3, bufbytes/frame 870228 to 822785; first window contended in pairs 4/5/7 tails gave -10.05 +/- 3.44 ms/frame, same direction; scenes 56/56 bit-identical and golden, full-asset captures byte-identical; combined vertex+index single buffer measured first and invalid in WebGL (sticky buffer binding type, black screen), reverted |
| 8 | 2026-12-26 | Audio mixer hot loops (Neon sweep 2 candidate, validated by Muse): slice fast paths in MixScratch::accumulate_clip eliminate per-sample i32.rem_u division and bounds checks; Float32 stereo ring fast path in encode_chunk eliminates per-sample memory.copy/br_table dispatch on the Web Audio path; zero-gain skip after tap recording | PR, counter-bar improvement, frame flat on software GL | 7 interleaved pairs vs parent aac8c27, demo088-test1 800x600 software GL, counters gate on, load 1.58 at start: paired -0.02 +/- 0.13 ms/frame, fps ratio median 1.000, p50/p99/jitter ratios 1.000, pooled p99 65 vs 65 ms; S_Update was 8.19% of GeckoMain active CPU (~0.995 ms/frame) in the post-aac8c27 profile and audio mixing verified active during timedemo (Float32 stereo, 24 voices, DMA painted advancing), but GeckoMain overlaps the ~35 ms software-GL CanvasRenderer wall frame, so the saving does not reach wall frame time on this host; binary check: i32.rem_u sites 120 to 79, memory.copy sites 2571 to 2025, br_table sites 1702 to 960, per-sample mixer divisions and encode copies eliminated; seeded playback compare 4228 vs 4228 events, 0 differences, screenshots identical; sound equivalence vs C 0 differences |

### Attempt 0 evidence

All numbers below are host proxy: remote GCP host, 8 vCPU,
software GL (llvmpipe), Firefox, demo088-test1, 800x600, 1200
presented frames per run, 60 warmup, interleaved randomized
pairs, seed 20261225. Direction transfers to a real GPU,
magnitude does not. Measurements were taken on dist built from
branch head be406a9 (gate-overhead run) and its immediate
predecessor 8d4c4cc (A/A run; the only change between them is
the frame clock moving from EM_ASM_DOUBLE/performance.now to
clock_gettime and a rebase, no rendering or counting change).
ioquake3.wasm 2,863,493 bytes at be406a9 (size reported, not
gated).

A/A noise floor, same dist both sides, gate on, 7 pairs,
2026-12-25 22:32-22:46 UTC. Host load 0.58 at start; pairs 1-6
ran with no co-tenant compute (only idle http servers from
another worktree), load during the run was the measurement's
own software-GL Firefox. Pair 7 was hit by a co-tenant
campaign's browser arriving mid-pair: both sides slowed
(aa-b 46.29 ms avg, aa-a 55.46 ms) and load read 7.44 at
completion. The pair is kept in the record, not discarded.

- Per-pair fps ratio aa-a/aa-b: 0.997 0.998 0.995 0.999 0.997
  0.998 0.835. Median 0.997, mean 0.974 +/- 0.057 (95% CI);
  excluding the contended pair 7, ratios span 0.995-0.999.
- Paired p50 ms ratio: 1.000 in every uncontended pair, 1.098
  in pair 7. Median 1.000, mean 1.014 +/- 0.034.
- Paired p99 ms ratio: 1.000 0.971 1.015 0.985 1.000 1.000
  1.753. Median 1.000, mean 1.103 +/- 0.265.
- Paired jitter ms ratio: 1.000 0.920 1.040 0.958 1.000 1.000
  2.615. Median 1.000, mean 1.219 +/- 0.570.
- Pooled frame ms (n=8400 per side, includes contended pair 7,
  so tails are not a clean floor): aa-a p50 44.00 p95 66.00
  p99 103.00 jitter 59.00 hitch 1.87%; aa-b p50 43.00 p95
  62.00 p99 70.00 jitter 27.00 hitch 0.19%.
- Verdict from perf.py: CI includes 1.0, no significant
  difference. Working floor on a quiet host: median frame time
  resolves well under 1%; p99 resolves to about +/-3% and
  jitter to about +/-8% at 7 pairs. Tail claims need a quiet
  host or more pairs.

Counter overhead, gate off vs gate on, same dist, 7 pairs,
2026-12-25 23:05-23:23 UTC. This run is contended and marked
as such: load 1.15 at start with a co-tenant Web Content
process at 99% CPU, ramping to load 7.86 at completion as the
co-tenant campaign's Firefox runs cycled through. Interleaving
keeps the comparison paired, but the noise band is wide.

- gate-off median 19.4 fps, 51.58 ms avg; gate-on median
  20.1 fps, 49.73 ms avg (raw medians under drifting load;
  paired ratios are the evidence).
- Paired fps ratio gate-off/gate-on: median 0.996, mean
  0.983 +/- 0.036 (95% CI), per pair 0.996 1.019 0.951 1.023
  0.958 0.924 1.012. CI includes 1.0: no gate overhead is
  detectable at this noise level, and the point estimate does
  not favor gate-off. A tighter bound needs a quiet host; the
  gate-off path is a bool check per counter site with no
  allocation, and unit tests pin that disabled counters stay
  zero while calls still forward.
- Gate state evidence in the same runs: gate-off produced no
  gpu-counters line; gate-on produced the toggle line and
  counters (draws/frame 210.3, uniforms/frame 2292.5,
  vao/frame 381.4, bufbind/frame 342.1, texbind/frame 118.4,
  bufbytes/frame 933861, over 1297 presented frames including
  load).

Checks executed on the remote host at be406a9: full
tools/sanity.py --baseline origin/main clean (forbidden-paths,
check-no-assets, rust-guardrails, rewrite-stats, cargo-fmt,
cargo-check, cargo-clippy, cargo-test, python-syntax,
check-specs); artifact guardrails pass (445 host imports,
exact match; the EM_ASM_DOUBLE import that failed CI at
8d4c4cc is gone); renderer scenes --negative-test PASS, 56 of
56 identical to the bit and 56 of 56 golden pictures match,
faults noticed; tools/tests/test_perf.py 5 tests OK;
git diff --check clean; corpus goldens verify against
goldens.lock (8 sessions) with the pinned harness pack.
loop evaluate could not run in this worktree: its baseline is
the local main branch, which is checked out stale in a sibling
worktree, so its trusted sanity judged the branch by an old
rewrite-stats generation. Direct sanity against origin/main
is the evidence instead. CI green on be406a9 (loop-tests,
rust-guardrails, wasm, each x2).
