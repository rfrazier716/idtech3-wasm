# Developer tools

Every tool in the repo, what it is for, and how to call it. All
commands run from the repo root unless stated. Invocations below were
verified against each tool's `--help` or header comment; where a tool
has good `--help`, this page gives the common path and points there
for the rest.

First time here:

```bash
./tools/setup.sh                  # emsdk 6.0.12 + Rust + venv + Firefox
source ~/.emsdk/emsdk_env.sh
./tools/build.sh                  # engine -> dist/
./tools/fetch-assets.sh           # OpenArena 0.8.8 -> dist/baseoa/
python3 tools/make-harness-pack.py  # minimal pack -> dist/baseoa/harness.pk3
.venv/bin/python harness/smoke.py   # menu boot + screenshot check
./tools/sanity.py --quick           # cheap rules before committing
```

## Index

| Tool | Purpose | Invocation | Inputs -> outputs | When |
|---|---|---|---|---|
| [setup.sh](#setup-and-build) | One-time toolchain install | `./tools/setup.sh` | network -> `~/.emsdk`, `.venv/` | New checkout |
| [build.sh](#setup-and-build) | Product engine build | `./tools/build.sh` | `engine/`, `rust/`, `binder/` -> `dist/` | Every engine change |
| [binder/build.sh](#setup-and-build) | Rust static lib for the engine | `binder/build.sh OUT_DIR [--profile]` | `rust/` -> `OUT_DIR/libidt3_binder.a` | Called by build scripts |
| [fetch-assets.sh](#setup-and-build) | OpenArena assets | `./tools/fetch-assets.sh` | network -> `dist/baseoa/*.pk3` | Before playing/smoke `--full` |
| [make-harness-pack.py](#setup-and-build) | Minimal asset pack for checks | `python3 tools/make-harness-pack.py [--map M]...` | `dist/baseoa/` -> `dist/baseoa/harness.pk3` | Before harness runs |
| [build-c-renderer.sh](#comparison-and-profile-builds) | C-renderer comparison baseline | `./tools/build-c-renderer.sh` | source -> `harness/out/c-dist/` | Renderer diffs, perf baseline |
| [build-profile.sh](#comparison-and-profile-builds) | PGO-counter build | `./tools/build-profile.sh` | source -> `dist-profile/` | Before `profile.py` |
| [build-reference-map.sh](#comparison-and-profile-builds) | Linker map of frozen all-C reference | `./tools/build-reference-map.sh` | `loop/reference.json` -> `build/reference.map` | Guardrails artifact mode |
| [sanity.py](#gates-and-guards) | Cheap deterministic rules | `./tools/sanity.py [--quick]` | working tree -> pass/fail list | Before every commit |
| [check-rust-guardrails.py](#gates-and-guards) | Rust architecture/size/seam rules | `python3 tools/check-rust-guardrails.py source\|product\|harness` | source or `dist/` -> pass/fail | Rust changes, CI |
| [check-review-triggers.py](#gates-and-guards) | 1:1-port symptom scan | `python3 tools/check-review-triggers.py [--range REV]` | `rust/`, `binder/` -> findings | Reviewing a Rust slice |
| [check-no-assets.sh](#gates-and-guards) | No game data in repo | `./tools/check-no-assets.sh [--staged]` | git file list -> pass/fail | Pre-commit, CI |
| [gen-rewrite-stats.py](#gates-and-guards) | Seam instrumentation tables | `python3 tools/gen-rewrite-stats.py [--check]` | `binder/seams.toml` -> generated tables | After adding a seam |
| [gen-check-catalog.py](#slice-checks-harnesschecks) | This catalog's check table | `python3 tools/gen-check-catalog.py [--check]` | `harness/checks/*/check.json` -> `docs/tools/checks.md` | After adding a check |
| [smoke.py](#harness) | Boot/menu/map/demo smoke | `.venv/bin/python harness/smoke.py [--map M]` | `dist/` -> screenshot + verdict | Quick engine sanity |
| [playback.py](#harness) | Seeded demo record/compare | `.venv/bin/python harness/playback.py record\|compare\|compare-ledgers` | demo + dist -> ledger dir / diff | Equivalence work |
| [ui_server.py](#harness-ui) | Baseline vs candidate, frame-stepped | `python3 harness/ui_server.py` | two dists -> http://localhost:8940/ | Eyeballing a divergence |
| [corpus.py](#corpus) | Fixed corpus S1-S8 front door | `./tools/corpus.py list\|verify\|run\|record` | dist + locked goldens -> verdict | Reproduce a gate failure |
| [harness/corpus/session.py](#corpus) | One corpus session driver | see [Corpus](#corpus) | dist + golden -> artifacts | Called by corpus tooling |
| [Slice checks](#slice-checks-harnesschecks) | 93 provisional per-behavior checks | `.venv/bin/python harness/checks/<name>/check.py --negative-test` | crate/dist -> verdict | Behavior the corpus cannot see |
| [cbot trace.py](#cbot-tools) | Match capture + playback scrubber | `.venv/bin/python harness/checks/cbot-match/trace.py --map aggressor` | match -> scrubber HTML + data | Debugging bot behavior |
| [cbot eval.py](#cbot-tools) | Bot behavior eval matrix | `.venv/bin/python harness/checks/cbot-match/eval.py` | matches -> `EVAL.md` data | Before/after tuning |
| [perf.py](#performance) | Timedemo fps, product vs baseline | `.venv/bin/python tools/perf.py` | dists -> fps/frame-time table | Renderer perf |
| [profile.py](#performance) | Executed-instruction progress metric | `.venv/bin/python tools/profile.py run` | `dist-profile/` -> coverage/profile JSON | Rewrite progress |
| [loop CLI](#eval-loop) | Agent iteration loop + gate | `python3 -m loop status` etc. | branch -> gate verdict | Loop operation |
| [Tool tests](#tool-tests) | Unit tests for the tools above | `python3 -m unittest discover tools/tests -v` | - | Changing a tool |

## Setup and build

### `tools/setup.sh`

One-time setup: pinned Emscripten 6.0.12 into `~/.emsdk` (override
with `EMSDK_DIR`), pinned Rust via rustup (version from
`binder/rust-toolchain.toml`), `.venv/` with Playwright + Pillow, and
Playwright Firefox. Fails early with the apt line if system packages
are missing (Debian/Ubuntu/WSL:
`git curl cmake build-essential xz-utils python3 python3-venv unzip xvfb libgl1-mesa-dri`).
Idempotent; rerun after a partial failure. In each new shell:
`source ~/.emsdk/emsdk_env.sh`.

### `tools/build.sh`

Product build: builds the Rust binder, configures CMake with scoped
emcc/em++ (never export `CC=emcc` globally; host tools need the host
compiler), and assembles `dist/` (wasm, JS, `web/` page and overlay).
Needs emsdk sourced. Failure mode to know: after a failed CMake
configure, `rm -rf build` before retrying; a poisoned cache keeps
failing. Serve the result with
`python3 -m http.server -d dist 8000`.

This default build is the distribution build. In particular it
excludes the cbot test instrument entirely: a shipped client cannot
turn cbot on, because none of it is compiled in. For local
profiling and harness runs only, opt in explicitly:

```bash
IDT3_CBOT=1 ./tools/build.sh   # profiling build, do not distribute
# then, at runtime, cl_cbot still defaults off:
#   +set cl_cbot 1
```

`IDT3_CBOT=1` passes the binder `cbot` Cargo feature and CMake
`-DIDT3_CBOT=ON` together; `tools/build-profile.sh` honors the same
opt-in. Rebuilding without it returns `dist/` to the distribution
configuration. The flag controls the shipped binary; it is not
anti-cheat against a client rebuilt from source.

![OpenArena menu in the Wasm engine](../images/compare-menu.jpg)

*The product build's menu, captured in-engine by the smoke harness.
Left/right comparison screenshots like this live in `docs/images/`.*

### `binder/build.sh`

`binder/build.sh OUT_DIR [--profile]` builds
`OUT_DIR/libidt3_binder.a` from the Rust workspace for
`wasm32-unknown-emscripten`. Called by the engine build scripts; run
it directly only when debugging the Rust link. `--profile` emits LLVM
IR and instruments it with emsdk's clang for `tools/profile.py`.
Fails if the active rustc is not the pinned version.

### `tools/fetch-assets.sh`

Downloads OpenArena 0.8.8 (sha256-pinned, resumable into `.cache/`)
and copies `baseoa/*.pk3` into `dist/baseoa/`. Assets are never
committed. Retail Quake III pk3s are bring-your-own: copy into
`dist/baseq3/` locally.

### `tools/make-harness-pack.py`

Builds the minimal harness pack (`dist/baseoa/harness.pk3`, ~28MB)
from the fetched OpenArena set: maps `aggressor`, `oa_shouse`, and
`oa_ctf2` by default; `--map` is repeatable, `--baseoa`/`--out`
override paths. The harness uses this pack by default, not the full
366MB set (`--full` on smoke/playback). Rerun after fetching assets
or when a check needs a new map in the pack.

## Comparison and profile builds

These never touch `build/` or `dist/`; each writes its own tree.

- `tools/build-c-renderer.sh` builds the engine with the C renderer
  the Rust renderer replaced, into `build/c-renderer/` and
  `harness/out/c-dist/`. Comparison baseline only, for
  `renderer-scenes --baseline-dist`, `tools/perf.py`, and the harness
  UI. Needs emsdk sourced.
- `tools/build-profile.sh` builds with LLVM PGO entry counters
  (`harness/profile_hook.c`) into `build-profile/` and
  `dist-profile/`, keeping function names in the wasm name section.
  Inlined functions attribute to callers; that is accepted and
  documented in the script header.
- `tools/build-reference-map.sh` archives the frozen all-C reference
  commit from `loop/reference.json`, builds it with its own build
  script, and keeps `build/reference.map` so guardrails can prove a
  retired C symbol existed. `check-rust-guardrails.py needs-reference`
  tells you whether you need it.

## Gates and guards

### `tools/sanity.py`

Cheap deterministic rules, run before every commit. Every check runs;
all failures print with the rule and a fix hint. Exit 1 if any fail.

```bash
./tools/sanity.py                 # working tree vs HEAD
./tools/sanity.py --quick         # skip cargo check/clippy/test
./tools/sanity.py --baseline SHA  # committed diff SHA...HEAD (gate mode)
./tools/sanity.py --only check-no-assets,python-syntax
./tools/sanity.py --skip cargo-test
```

Checks: forbidden paths, asset guard, Rust guardrails (including the
check negative-test documentation rule), rewrite-stats freshness,
cargo fmt/check/clippy/test (fmt and clippy judge only changed
files), Python syntax, check specs. Needs no emsdk. Failing sanity at
the gate is an admission rejection, so a local pass saves a cycle.

### `tools/check-rust-guardrails.py`

Architecture rules for the Rust engine (dependency edges, seam
ledger, host imports, size accounting). Policy lives in
`rust/guardrails.toml`, `rust/DEPENDENCIES.md`,
`rust/wasm-imports.txt`, `binder/seams.toml`, `binder/retired.toml`.

```bash
python3 tools/check-rust-guardrails.py source          # needs cargo, no build
python3 tools/check-rust-guardrails.py product         # needs build.sh output
python3 tools/check-rust-guardrails.py harness         # needs build-harness.sh output + emsdk
python3 tools/check-rust-guardrails.py harness --feature cbot  # IDT3_CBOT=1 harness build
python3 tools/check-rust-guardrails.py harness --without-feature rust-pc  # IDT3_RUST_PC=0 escape hatch (likewise rust-botlib)
python3 tools/check-rust-guardrails.py harness --write-imports  # accept new harness host imports
python3 tools/check-rust-guardrails.py needs-reference # exit 0 if harness needs the reference map
```

Seams declared with a `feature` in `binder/seams.toml` (`cbot` for
profiling builds; `rust-pc` and `rust-botlib`, product defaults
since the M5 flip) exist only in builds with that feature on.
Harness mode judges the harness default unless `--feature` /
`--without-feature` say otherwise: seams in the judged set must be
present and linked like any other seam, seams outside it absent
from the binder library and unlinked in the harness build, which is what
proves a distribution build carries no cbot, the default build
really links the Rust PC parser and botlib, and an escape-hatch
build carries neither.

`--wasm/--map/--reference-map/--binder-lib` override artifact paths.
Source checks read tokens, not text, and do not expand macros.

### `tools/check-review-triggers.py`

Scans Rust slices for symptoms of a 1:1 C port: function names copied
from C, files named after C files, integer status returns,
output parameters, `MAX_*`-sized arrays.

```bash
python3 tools/check-review-triggers.py                    # all of rust/ + binder/
python3 tools/check-review-triggers.py --range main...HEAD
python3 tools/check-review-triggers.py --range main --c-ref engine/code/qcommon/huffman.c
```

Exit 0 nothing flagged, 1 flagged, 2 could not run. A finding starts
a review and proves nothing; no finding is not a clean bill either.

### `tools/check-no-assets.sh`

Repository stays code: no pk3s, archives, media, or files over 1MB
outside `engine/`. Sole exception: documentation screenshots
`docs/images/*.jpg|png` at most 256KB. `--staged` judges staged
files only (pre-commit hook; enable once per clone with
`git config core.hooksPath .githooks`).

### `tools/gen-rewrite-stats.py`

Regenerates rewrite-share instrumentation from `binder/seams.toml`:
the seam table in `binder/src/stats.rs`, the C name table in
`engine/code/qcommon/rewrite_stats.h`, and a stats guard at the top
of every binder `extern "C"` function lacking one. Idempotent; run
it after adding a seam and commit the result. `--check` fails if
stale and writes nothing (that is what sanity runs). `--root DIR`
judges another tree.

## Harness

Design: [docs/harness.md](../harness.md). Usage detail and the
Firefox/llvmpipe browser rationale: [harness/README.md](../../harness/README.md).
Determinism is pinned with `timedemo` + `fixedtime 50`,
`harness_seed`, and `harness_ledger` (state snapshot + in-engine
screenshot every 30 frames, sound events at the cgame trap layer).
Playwright is the browser host, not the camera; screenshots are taken
by the engine because WebGL canvas page screenshots come back black.
With no `DISPLAY`, smoke/playback re-exec under `xvfb-run`.

### `harness/smoke.py`

Boot checks against `dist/` (override with `--dist`):

```bash
.venv/bin/python harness/smoke.py                          # menu + screenshot
.venv/bin/python harness/smoke.py --map aggressor --wait-frames 1200
.venv/bin/python harness/smoke.py --timedemo --wait-frames 600
.venv/bin/python harness/smoke.py --full                   # full asset set
.venv/bin/python harness/smoke.py --seeded-playback --seed 1337 --samples 20
```

`--seeded-playback` runs the seeded demo twice on the same build and
diffs ledgers and screenshots; it is the determinism self-check.
`--browser chromium` keeps the old path for comparison; Chromium's
SwiftShader segfaults on this engine, so Firefox is the default.

### `harness/playback.py`

Seeded deterministic demo playback, record and compare. `--demo`
takes a demo name in the loaded pack (default `demo088-test1`) or a
path to a `.dm_68`/`.dm_71` file, injected into the engine FS; its
map and assets must be in the pack (`--full` for the complete set).
Demos are never committed.

```bash
.venv/bin/python harness/playback.py record --demo demo088-test1 \
    --seed 1337 --samples 20 --out harness/out/golden
.venv/bin/python harness/playback.py compare --demo demo088-test1 \
    --seed 1337 --baseline-dist dist-main --candidate-dist dist \
    --out harness/out/compare
.venv/bin/python harness/playback.py compare-ledgers \
    harness/out/golden harness/out/compare/candidate
```

Record output: `ledger.jsonl`, `screenshots/`, `meta.json`,
`console.log`. Exit 0 equivalent within tolerance (ledger semantic
diff, screenshots perceptual), 1 divergence, 2 usage/setup error.

![Seeded demo playback frame](../images/demo-playback.jpg)

*Demo playback captured in-engine during seeded playback; these
frames are the perceptual half of the ledger comparison.*

### Harness UI

`python3 harness/ui_server.py [--port 8940] [--baseline-dist DIR]
[--candidate-dist DIR]` serves `harness/ui/` with baseline and
candidate builds side by side, both running the same seeded demo
paused at the first ledger sample. Step 1/10/30 frames or auto-run
at 5-240 fps; the state table highlights diverging fields and the
sound panel shows the latest events per side. Defaults: baseline is
the frozen all-C reference dist if present, else `dist/`; candidate
is `dist/`. Stdlib only, no venv needed.

![Harness UI: baseline and candidate in lockstep](../images/harness-ui.jpg)

*Harness UI at frame 30 of demo088-test1, seed 1337, both panes the
same build: state sample and sound events in sync. A divergence
turns the status line red and highlights the differing rows.*

## Corpus

The fixed corpus (sessions S1-S8) is the gate's scenario law: menu
boot and seeded demo, bot matches, CTF, server lifecycle, network
schedule, renderer scenes, synthetic VMs, each against a locked
golden. Design and golden provenance:
[harness/corpus/README.md](../../harness/corpus/README.md).

### `tools/corpus.py`

Developer front door; runs the same sessions through the same code
as the gate so a gate corpus failure reproduces locally.

```bash
./tools/corpus.py list                  # S1-S8: channels, goldens, budgets
./tools/corpus.py verify [--ensure]     # cached goldens match goldens.lock?
./tools/corpus.py run S1                # one session vs its locked golden
./tools/corpus.py run --all --slots 2   # whole corpus, 2 at a time
./tools/corpus.py record --all --i-know-this-moves-the-golden \
    --reason "why the golden must move"  # operator only
```

Exit 0 pass, 1 session failed or goldens mismatch, 2 usage/setup
error or refused record (nothing touched). Recording moves the
golden for the whole corpus only and requires the flag plus a reason.

### `harness/corpus/session.py`

One session driver, normally invoked by `tools/corpus.py` or the
loop, not by hand:

```bash
.venv/bin/python harness/corpus/session.py record \
    --session demo --dist REFERENCE_DIST --out GOLDEN_DIR
.venv/bin/python harness/corpus/session.py run \
    --session demo --dist dist --golden GOLDEN_DIR --out harness/out/s1
```

`record` leaves only golden artifacts in `--out`; `run` leaves
candidate artifacts under `--out/<step>/` and exits 0 when equivalent.

## Slice checks (`harness/checks/`)

93 provisional checks for behavior the corpus cannot observe. Each
check is a directory with `check.py`, `check.json`, and `README.md`
(scenario, thresholds with measured values, negative tests). A check
calls Rust crates natively or drives a live match, declares its root
`crates` in `check.json` for scoped selection, and carries an
`expires` date; checks are scaffolding with a retirement path into
the corpus, not permanent test surface.

How selection works: the gate runs a check's `commands` only when
the candidate diff mutates a crate the check's root crates
transitively depend on (or the check itself). `sweep_commands`
(negative tests, determinism re-runs, variants) run in the periodic
sweep and on the attempt that adds or changes the check. A check
retired into the corpus has `"corpus_session"` set and empty
`commands`; the corpus step judges it and the sweep still runs its
negative tests.

Run any check directly from the repo root:

```bash
.venv/bin/python harness/checks/bot-match/check.py \
    --dist dist --out harness/out/bot-match --negative-test
.venv/bin/python harness/checks/qvm-runtime/check.py --negative-test
.venv/bin/python harness/checks/cbot-match/check.py \
    --dist dist --out harness/out/cbot --negative-test
.venv/bin/python harness/checks/cbot-match/check.py \
    --dist dist --out harness/out/cbot-correction \
    --correction --negative-test
```

`--negative-test` is the important flag: it injects named faults and
requires each to fail its named assertion for its own reason. A fault
leg passing, or failing only because output differs, is a check
failure. Most checks accept `--dist`, `--out`, `--seed`, `--timeout`;
each check's `--help` and README are authoritative.

Full catalog with crates, expiry, and exact gate/sweep commands:
[checks.md](checks.md), generated from `check.json` by
`tools/gen-check-catalog.py`. Rerun the generator after adding or
changing a check; `--check` fails if the catalog is stale.

## cbot tools

cbot is the client-side bot instrument: it drives the local player
from snapshot state only (`cl_cbot 1`, default off) to stress client,
server, and network and to measure prediction correction. Check and
thresholds: [harness/checks/cbot-match/README.md](../../harness/checks/cbot-match/README.md).

All three tools below need a profiling build first:
`IDT3_CBOT=1 ./tools/build.sh`. The default distribution build
excludes cbot entirely (a shipped client cannot enable it), and
each tool fails up front on such a `dist/` with that hint.

### `harness/checks/cbot-match/trace.py`

Captures one headless match as a reusable playback scrubber:

```bash
.venv/bin/python harness/checks/cbot-match/trace.py \
    --map aggressor --seed 1337 --ticks 2400 --bots 4 \
    --dist dist --out harness/out/cbot-trace
```

Runs with `cl_cbot_debug 2`, recording per frame the inputs cbot was
handed, its internal state (goal, route, target, aim, weapon latch,
stuck recovery), and the emitted intent. Output is a self-contained
scrubber directory (`index.html` + `data.json`): full-match timeline
with event markers (fire, stuck, death, kill, pickup, weapon switch,
cliff fall), click a marker to jump with 30 frames of context each
side, play/pause/speed, arrow-key stepping, top-down map with
oriented entity wedges and view cone, synced screenshots, entity
table, and a state panel highlighting fields that changed between
frames. Generated data stays out of the repo.

![cbot event scrubber at a kill event](../images/cbot-scrubber.jpg)

*The scrubber at the first kill of an aggressor trace: event list
and summary left, top-down map with view cone and target ring
center, synced screenshot right, internal state and entity table
below.*

### `harness/checks/cbot-match/eval.py`

Behavior eval matrix (aggressor + oa_shouse, four seeds, 2400 ticks,
four bots, plus a paired no-nav leg):

```bash
.venv/bin/python harness/checks/cbot-match/eval.py --dist dist
.venv/bin/python harness/checks/cbot-match/eval.py \
    --leg aggressor:1337:none        # single leg: map:seed:fault
```

Writes the results JSON beside the check; `EVAL.md` in the same
directory records metric definitions and the before/after tables.
Use it to judge tuning changes; use `trace.py` to see why a number
moved.

![cbot eval trajectories](../images/cbot-eval-trajectories.jpg)

*Eval trajectory contact sheet: where the bot actually went, per leg,
with stuck locations marked.*

## Performance

### `tools/perf.py`

Renderer perf: timedemo fps and frame time, product vs C baseline,
in a real browser via Playwright. Timedemo advances demo time 50ms
per rendered frame regardless of wall clock, so every build does
identical work and wall time is the measurement.

```bash
.venv/bin/python tools/perf.py
.venv/bin/python tools/perf.py --runs 5 --width 1920 --height 1080
.venv/bin/python tools/perf.py --dist dist --baseline-dist harness/out/c-dist
.venv/bin/python tools/perf.py --software   # CI config: Firefox + llvmpipe
```

Defaults: product `dist/`, baseline `harness/out/c-dist` if present
(build it with `build-c-renderer.sh`), three runs each, median
reported. Headed with real GPU by default so a desktop run measures
the actual graphics stack; `--software` measures CPU rasterization,
not a GPU. Background: [docs/perf.md](../perf.md).

### `tools/profile.py`

Deterministic executed-instruction measurement with frozen weights:
the rewrite progress metric, repeatable unlike wall time.

```bash
source ~/.emsdk/emsdk_env.sh && ./tools/build-profile.sh
.venv/bin/python tools/profile.py run --repeat 2 --samples 10
.venv/bin/python tools/profile.py run --samples 10 --freeze-baseline
```

Runs the seeded demo on `dist-profile/`, dumps PGO counters at the
final ledger sample, writes `coverage.json` + `profile-report.json`,
and prints top legacy functions by executed-instruction estimate.
`--repeat 2` verifies counts are identical across runs.
`--freeze-baseline` saves weights and totals to
`loop/profile-baseline.json`; rebaselining is a deliberate,
documented event. Estimate caveats are in the tool's `--help`.

## Eval loop

`python3 -m loop` is the agent iteration loop: branch, agent picks
one task, commit, independent harness gate, merge or keep branch.
Design and operating rules: [loop/README.md](../../loop/README.md).
The commands a human is most likely to run:

```bash
python3 -m loop status        # attempt counts, latest, cost, blocks
python3 -m loop history       # recent attempts
python3 -m loop evaluate      # gate current branch vs main baseline
python3 -m loop progress      # ours-vs-legacy trend; progress.csv/.svg
python3 -m loop sweep         # negative tests + determinism on main
python3 -m loop corpus verify # locked corpus goldens intact?
python3 -m loop run-once --agent dry-run   # one iteration, no model
python3 -m loop resume [--attempt ID]      # resume interrupted attempt
```

Operator-only surfaces (`corpus record`, `gate-regress`,
`--override-limits`, `--allow-gate-changes`) are documented in
`loop/README.md`; attempts cannot edit gate code (`harness/`,
`loop/`, `tools/profile.py`, `tools/check-no-assets.sh`).

## Tool tests

```bash
python3 -m unittest discover tools/tests -v   # guardrails, sanity, corpus, triggers
python3 -m unittest discover loop/tests -v    # eval loop
(cd rust && cargo test)                      # Rust crates, native
```

Guardrail and trigger tests seed one violation or more per rule, so
a rule change without a test change shows up here first.

## Where things write

| Path | What | Committed? |
|---|---|---|
| `dist/` | Product build + fetched assets | No (gitignored) |
| `dist-profile/`, `harness/out/c-dist/` | Profile / C-baseline builds | No |
| `build/`, `build-profile/`, `build/c-renderer/` | CMake trees, linker maps | No |
| `harness/out/` | Ledgers, goldens, screenshots, check output, traces | No |
| `.cache/` | Downloaded OpenArena zip | No |
| `docs/images/*.jpg` | Documentation screenshots, each at most 256KB | Yes |
| `docs/tools/checks.md` | Generated check catalog | Yes |
