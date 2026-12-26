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

Ranked by measured share from the Attempt 1 census (evidence
below; remote GCP host, main db5d235, software GL where a
browser is involved). The census overturned the renderer-first
ranking: the largest measured cost in the client frame is not
GL submission, it is the per-trap client-host answer path.

1. **Client-host per-trap answer rebuild**
   (`BinderClient::answer`, binder/src/client_host.rs). 45.2%
   self-time and 52.8% inclusive of content-process main-thread
   CPU in the named-stack profile, called on every cgame trap.
   Each call clones step actions/effects/requests, compares the
   full configstring table, rebuilds the snapshot payload Vec
   (player plus every entity word), formats download-cvar text,
   and reorders the action list, whether or not anything
   changed. Mechanism: rebuild mirrors only on change or once
   per frame, move instead of clone. Measured by interleaved
   frame time plus profile share. Collision: Emscripten removal
   deletes the binder, so the fix belongs in runtime/client
   where possible; a binder-only fix is justified only if cheap,
   because the payoff is immediate and large.
2. **Uniform-set deduplication.** 2292.5 sets/frame gate-on
   (210.3 draws, about 10.9 sets/draw vs C 2.5). Cache last-set
   values per program, upload only what changed. Measured by
   uniform sets/frame (target toward ~350) plus interleaved
   frame time. UBO redesign only if dedup leaves a measured
   remainder. Collision: Emscripten removal moves the
   wasm-to-JS crossing cost; optimize above the `Gpu` trait.
3. **QVM execution.** `idt3_rs_vm_run` 8.5% self-time in the
   client profile; server `call_game` 46.6% exclusive sampled
   CPU in the native bot match (interpreter inlined). Guest
   bytecode interpretation is the second engine cost on both
   sides. Mechanism candidates need their own hypothesis card
   (dispatch, guest-memory access checks: `set_byte` alone was
   4.4% sampled server CPU). Collision: botlib guest brain runs
   through the same interpreter; sequence with the botlib
   campaign so statistical evaluation is not contaminated.
4. **VAO/buffer bind churn and dynamic upload.** VAO binds
   381.4/frame, buffer binds 342.1/frame, upload bytes
   932,139/frame; `DynamicStream::upload` 7.1% inclusive and
   `glBufferSubData` 5.2% inclusive in the client profile.
   Persistent VAOs for static geometry, ring-buffer path for
   streaming vertices. Measured by binds/frame and
   bytes/frame plus frame time. Collision: Emscripten removal,
   as above.
5. **Allocation churn.** malloc 2.2% + free 1.2% self-time,
   RawVec reserve 4.7% inclusive as a child of `answer`, about
   5.5% self-time in alloc paths overall. Mostly downstream of
   candidate 1; re-measure after it before a standalone attempt.
6. **Server snapshot composition.** `compose_snapshot` 4.7%
   inclusive sampled CPU in the 8-bot native match. Below the
   client-side costs; a candidate only after 1-4 or if a
   dedicated-server profile shows it larger.
7. **Sound mixing.** `MixScratch::mix_range` 1.1% self-time.
   Real but small at demo scale; revisit with more voices.
8. **Texture-bind caching.** 118.4 binds/frame. Standalone only
   if still visible after 1-4.
9. **Harness observer tax.** `observer_tick` 30.7% exclusive
   sampled CPU in the native match runner, even with recording
   off. That is harness, not product, but it taxes every botlib
   evaluation run. Collision: botlib campaign owns the runner;
   sequence there, do not fork it here.

## Collision notes

Collisions are named per candidate and sequenced with the owning
campaign, never handled by excluding territory:

- **Botlib campaign:** fixes inside botlib or the shared script
  crate sequence so they cannot contaminate the mixed-lib
  statistical evaluation.
- **7.2 client/network:** merged and closed (PR #23). The
  client-host answer path it landed is census candidate 1; the
  re-baseline after its merge is the census itself.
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
| 0 | 2026-12-25 | Measurement foundation: rebase PR #9 onto main, gate counters/marks behind `r_perfCounters` (default off), in-engine per-frame capture with p50/p95/p99/jitter/hitch reporting, A/A noise floor | foundation landed in PR #9, merged db5d235 | A/A median ratio 0.997 (pairs 1-6: 0.995-0.999, pair 7 contended); gate overhead undetectable, paired ratio 0.983 +/- 0.036 contended; evidence below |
| 1 | 2026-12-25 | Hot-path census: measure share-of-cost across client frame, server tick, snapshot, QVM, load, sound, harness/build, and re-rank the backlog by measured share | census complete, backlog re-ranked; no optimization code | Client answer path 45.2% self CPU; uniforms 2292.5/frame; server 3.07 ms/tick at 8 bots native; evidence below |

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

### Attempt 1 evidence (hot-path census)

All measurements on the remote GCP host (8 vCPU), main
db5d235, 2026-12-25 23:40-24:00 UTC. Host load was 0.02-0.98
for the server and renderer-counter runs (quiet), rising to
about 4.6 during the corpus run from its own parallel sessions
plus co-tenants; contended numbers are marked. Browser numbers
are software GL (llvmpipe): direction transfers to a real GPU,
magnitude does not. No optimization code in this attempt.

| Area | Metric | Measured cost | Method |
|------|--------|---------------|--------|
| Client frame, trap answer path | share of content main-thread CPU | `BinderClient::answer` 45.2% self, 52.8% inclusive; RawVec reserve child 4.7% incl | Firefox profile, profile build (`--profiling-funcs` names), timedemo demo088-test1 800x600, 1200 frames, CPU-delta weighted |
| Renderer submission | counters/frame, gate on | draws 210.3, indices 56,550, state 183.2, program 64.2, uniforms 2292.5, texbind 118.4, bufbind 342.1, bufup 342.1, bufbytes 932,139, vao 381.4, clears 4.1 | perf.py 3 runs, counters refreshed on db5d235, identical to Attempt 0 |
| Renderer CPU | share of client CPU | render_view 12.7% incl, draw_generic_batch 9.4% incl, DynamicStream::upload 7.1% incl, glBufferSubData 5.2% incl | same Firefox profile |
| QVM execution (client) | share of client CPU | `idt3_rs_vm_run` 8.5% self, 9.2% incl; VM_Call 93.2% incl (all guest entry) | same Firefox profile |
| Prediction / client frame outside renderer | share | not separable from cgame QVM plus answer path without new instrumentation; CL_CGameRendering 87.0% incl contains both | named as unmeasured separately, not guessed |
| Snapshot parse (client) | share | CL_ReadDemoMessage 6.9% incl | same Firefox profile |
| Allocation | share of client CPU | malloc 2.2% + free 1.2% self, alloc paths about 5.5% self overall | same Firefox profile |
| Sound mixing | share of client CPU | MixScratch::mix_range 1.1% self | same Firefox profile |
| Filesystem / inflate | share of client CPU | miniz inflate 0.6% self, load included in run | same Firefox profile |
| Server tick, native bot match | ms/tick, ticks/sec | 1 bot: 1.29 ms/tick sim (775 tps); 4 bots: 2.00 ms/tick (500 tps); 8 bots: 3.07 ms/tick (327 tps); marginal about 0.25 ms/bot | match-runner aggressor seed 1337, 2400 ticks, 3 reps each, medians; bot_traps/tick 533 / 623 / 746 |
| Server tick attribution | sampled CPU share, 8 bots | call_game 46.6% excl (QVM interpreter inlined), observer_tick 30.7% excl (harness), trap dispatch 15.5% incl, compose_snapshot 4.7% incl, GuestMemory set_byte 4.4% excl | gprofng sampling, 9600 ticks; coarse 0.01s quanta, shares indicative not exact |
| Snapshot composition (server) | share | compose_snapshot 4.7% incl sampled; bytes/snapshot not separately instrumented | gprofng, as above |
| Load / startup | wall | match-runner startup (pack, botlib init, map) about 0.24s (wall minus sim at 8 bots); smoke aggressor 1200 frames 21.1s median wall including browser start, load, and frames, not isolated time-to-first-frame | 3 reps each |
| Build (iteration tax) | wall | product incremental build 16.5s; profile build 99.3s; match-runner release build 25.1s | timed on remote host, load under 1 |
| Corpus (iteration tax) | wall | 4m50s for 8 sessions, 2 at a time; 7 pass, S8 synthvm fails the known virtual-clock check (carried, not census-caused) | tools/corpus.py run --all |
| Sanity (iteration tax) | wall | 39.4s full, clean (cargo-test 12.4s of it) | tools/sanity.py --baseline origin/main |

Census verdict: the backlog re-ranks with the client-host
per-trap answer rebuild first, ahead of uniform-set
deduplication. The renderer counters did not move on current
main. Server tick at 8 bots (3.07 ms native) is well inside a
50 ms tick budget; its costs are QVM interpretation and the
harness observer, not snapshot composition. Wasm size
2,913,789 bytes at db5d235, reported, not gated.
