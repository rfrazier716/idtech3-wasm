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
| 0 | 2026-12-25 | Measurement foundation: rebase PR #9 onto main, gate counters/marks behind `r_perfCounters` (default off), in-engine per-frame capture with p50/p95/p99/jitter/hitch reporting, A/A noise floor | see PR #9 | filled in below |

### Attempt 0 evidence

Filled in with the executed checks, counter-overhead comparison,
and A/A noise floor (host proxy, load recorded) before PR #9 is
presented for merge.
