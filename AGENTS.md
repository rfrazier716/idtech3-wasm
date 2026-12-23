# AGENTS.md

Cheat sheet for agents working in this repo. Read this first, then
`docs/plan.md`; `docs/behavior-tree.md` is the steering contract
for the Rust rewrite.

## What this is

A Rust-compatible QVM engine: Rust rewrite of id Tech 3 (from
ioquake3) respecting the QVM ABI, so existing QVM modules and pk3
content packs run unmodified. End goal: self-contained WebAssembly
with zero external dependencies — no Emscripten runtime or big
bloaty libraries for one/two functions in the final Wasm
(Emscripten is Phase 0 scaffolding only); idiomatic small Rust
crates (itertools etc.) are fine, don't reinvent, but every
dependency must earn its size/complexity. Assets are user-supplied
or fetched separately, never bundled. Wasm size budget
(`rust/guardrails.toml`) is a loose ceiling until Phase 9, not a
per-attempt constraint: harness hooks ship in the build the checks
play, so growth from corpus expansion is not bloat signal. Do not
spend attempt effort shrinking code to fit it or bump it per hook;
flag in the summary if you approach the ceiling. Principle and status:
`README.md` (keep it up to date, screenshots in `docs/images/`).

## Layout

- `engine/` — ioquake3 squashed subtree. Keep our changes small and
  marked `idtech3-wasm:` so subtree pulls merge cleanly. Anything
  that can live outside the engine goes in `web/`, `tools/`, or
  `harness/`.
- `rust/` — Cargo workspace of the Rust engine. Crates appear only with
  their first slice; layout, dependency and interface rules:
  `rust/README.md`. `rust/rust-toolchain.toml` is a symlink to the
  binder's.
- `binder/` — Rust static library linked into the C engine
  (transition-only FFI). `binder/build.sh` builds it and is called by
  the engine build scripts; rustc is pinned in
  `binder/rust-toolchain.toml`. Findings: `docs/fix-plan.md` 2.2. Rules:
  `binder/README.md`; every C/Rust crossing is listed in
  `binder/seams.toml`, replaced C in `binder/retired.toml`. After
  changing dependencies of `rust/` crates the binder uses, update
  `binder/Cargo.lock` too (the build is `--locked`).
- `web/` — embedding page + JS API (the consumer contract).
- `harness/` — event ledger, seeded playback, equivalence checks.
  `smoke.py` = smoke + seeded self-check; `playback.py` =
  record/compare CLI. Design: `docs/harness.md`, usage:
  `harness/README.md`.
- `docs/` — plan.md, fix-plan.md, architecture.md, behavior-tree.md,
  harness.md, coverage.md (which behavior is checked by what; UNKNOWN
  there means unchecked, not dead code).
- `tools/` — setup/build/fetch/pack/guard scripts (below).
- `loop/` — eval iteration loop: branch -> agent picks one task ->
  commit -> independent harness gate -> merge or keep branch.
  Design/commands: `loop/README.md`; agent prompt: `loop/prompt.md`;
- `dist/` — build output + fetched assets (gitignored).
- `harness/out/` — ledgers, goldens, screenshots, console logs
  (gitignored). Recorded ledger dirs live wherever `--out` points;
  by convention `harness/out/<name>/` containing `ledger.jsonl`,
  `screenshots/`, `meta.json`, `console.log`.

## Commands

Pinned emsdk: 6.0.12 (matches upstream ioquake3 CI). Pinned rustc:
1.100.1, through rustup. Harness
browser is Firefox/llvmpipe (Chromium SwiftShader segfaults on this
engine; see harness/README.md); smoke/playback re-exec under
`xvfb-run` when no DISPLAY. System deps (Debian/Ubuntu/WSL):
`sudo apt install git curl cmake build-essential xz-utils python3 python3-venv unzip xvfb libgl1-mesa-dri`.
After a failed CMake configure, `rm -rf build` before retrying
(a poisoned cache keeps failing). Never export `CC=emcc` globally:
host tools (lburg) need the host compiler; `tools/build.sh` passes
emcc/em++ scoped to the engine configure.

| Task | Command |
|---|---|
| One-time setup (emsdk, Rust, venv, Firefox) | `./tools/setup.sh` |
| Build engine to Wasm -> `dist/` | `source ~/.emsdk/emsdk_env.sh && ./tools/build.sh` |
| Sanity: cheap rules before every commit (`--quick`, `--baseline SHA`) | `./tools/sanity.py` |
| Rust crate tests (native; compare with the C sources) | `(cd rust && cargo test)` |
| Rust guardrails: source checks (fix-plan 3.4) | `python3 tools/check-rust-guardrails.py source` |
| Rust guardrails: built product (after `build.sh`, emsdk sourced) | `python3 tools/check-rust-guardrails.py artifact` (`--write-imports` accepts new host imports) |
| Review triggers: symptoms of a 1:1 port (fix-plan 3.5) | `python3 tools/check-review-triggers.py --range main --c-ref engine/code/qcommon/huffman.c` (no arguments: all Rust code; exit 1 = flagged, not proof) |
| Rust guardrails and review triggers: tests with seeded violations | `python3 -m unittest discover tools/tests -v` |
| Linker map of the all-C reference (only once `binder/retired.toml` has entries) | `./tools/build-reference-map.sh` |
| Fetch OpenArena assets -> `dist/baseoa/` | `./tools/fetch-assets.sh` |
| Build minimal harness pack (~28MB) | `python3 tools/make-harness-pack.py` |
| Serve / play in browser | `python3 -m http.server -d dist 8000` |
| Smoke: menu boot + screenshot | `.venv/bin/python harness/smoke.py` |
| Smoke: map load | `.venv/bin/python harness/smoke.py --map aggressor --wait-frames 1200` |
| Smoke: demo timedemo | `.venv/bin/python harness/smoke.py --timedemo --wait-frames 600` |
| Smoke: full 366MB asset set | `.venv/bin/python harness/smoke.py --full` |
| Seeded playback self-check (same build twice, diff) | `.venv/bin/python harness/smoke.py --seeded-playback --seed 1337 --samples 20` |
| Record golden ledger | `.venv/bin/python harness/playback.py record --demo demo088-test1 --seed 1337 --samples 20 --out harness/out/golden` |
| Record from demo file (pluggable) | `.venv/bin/python harness/playback.py record --demo ~/demos/match.dm_71 --seed 42 --full --out harness/out/match-golden` |
| Compare two builds, same demo+seed | `.venv/bin/python harness/playback.py compare --demo demo088-test1 --seed 1337 --baseline-dist dist-main --candidate-dist dist --out harness/out/compare` |
| Harness UI: baseline vs candidate frame-by-frame | `python3 harness/ui_server.py` then open http://localhost:8940/ (step 1/10/30, auto-run+speed, state diff; `--baseline-dist`/`--candidate-dist` to choose builds) |
| Diff two recorded ledgers | `.venv/bin/python harness/playback.py compare-ledgers harness/out/golden harness/out/compare/candidate` |
| Asset guard (also CI + pre-commit) | `./tools/check-no-assets.sh` (`--staged` for staged files) |
| Enable pre-commit hook (once per clone) | `git config core.hooksPath .githooks` |
| Eval loop: one iteration, no model | `python3 -m loop run-once --agent dry-run` |
| Eval loop: one iteration with a model (`claude-opus`, `neon-xhigh`, `neon-high`, `helium-xhigh`, `helium-high`; aliases `claude`, `agy`) | `python3 -m loop run-once --agent neon-high` |
| Eval loop: same harness, other model | `python3 -m loop run-once --agent agy --model gemini-4-carbon-high` |
| Eval loop: resume interrupted attempt | `python3 -m loop resume [--attempt <id>] [--no-push]` |
| Eval loop: status / history, with imputed (not billed) cost per model, limits, active blocks | `python3 -m loop status` / `python3 -m loop history` |
| Eval loop: run despite cost caps / failure budget (operator only, recorded) | `python3 -m loop run-once --override-limits --agent neon-high --task "..."` |
| Eval loop: gate current branch vs main | `python3 -m loop evaluate` |
| Eval loop: replay past verdicts + mutants through the gate (operator) | `python3 -m loop gate-regress [--only ID ...]` |
| Corpus t0 goldens: record once from the reference / verify (operator) | `python3 -m loop corpus record` / `python3 -m loop corpus verify` |
| Eval loop: attempt that must edit the gate (operator only) | `python3 -m loop run-once --allow-gate-changes --task "..."` |
| Eval loop: ours-vs-legacy progress trend/chart | `python3 -m loop progress` |
| Eval loop tests | `python3 -m unittest discover loop/tests -v` |
| Profile build (PGO counters) -> `dist-profile/` | `source ~/.emsdk/emsdk_env.sh && ./tools/build-profile.sh` |
| Measure executed-instruction progress | `.venv/bin/python tools/profile.py run --repeat 2 --samples 10` |
| Freeze/rebaseline progress baseline (deliberate) | `.venv/bin/python tools/profile.py run --samples 10 --freeze-baseline` |
| QVM runtime: Rust against the C interpreter (fix-plan 4.1) | `.venv/bin/python harness/checks/qvm-runtime/check.py --negative-test` |
| Snapshot codec: Rust against msg.c and huffman.c (fix-plan 4.2) | `.venv/bin/python harness/checks/snapshot-codec/check.py --negative-test` |
| Sound: Rust against the C software mixer (fix-plan 5.3) | `.venv/bin/python harness/checks/sound/check.py --negative-test` |
| Material scripts: Rust against tr_shader.c (fix-plan 6.1) | `.venv/bin/python harness/checks/material-scripts/check.py --negative-test` |
| Impact marks: Rust against tr_marks.c (fix-plan 6.2) | `.venv/bin/python harness/checks/impact-marks/check.py --negative-test` |
| Light sampling: Rust against tr_light.c (fix-plan 6.3) | `.venv/bin/python harness/checks/light-grid/check.py --negative-test` |
| Model tags and bounds: Rust against tr_model.c (fix-plan 6.4) | `.venv/bin/python harness/checks/model-tags/check.py --negative-test` |
| Picture files: Rust against tr_image_*.c and puff.c (fix-plan 6.5) | `.venv/bin/python harness/checks/image-files/check.py --negative-test` |
| Material definitions: Rust (not in the product yet) against ParseShader in tr_shader.c (fix-plan 6.6) | `.venv/bin/python harness/checks/material-parse/check.py --negative-test` |
| Material catalog & compilation: Rust (not in the product yet) against tr_shader.c (fix-plan 6.8) | `.venv/bin/python harness/checks/material-catalog/check.py --negative-test` |
| World visibility: Rust against R_MarkLeaves/R_RecursiveWorldNode in tr_world.c (fix-plan 6.9) | `.venv/bin/python harness/checks/world-visibility/check.py --negative-test` |
| Door and platform visibility: Rust against R_AddWorldSurface/R_AddBrushModelSurfaces in tr_world.c (fix-plan 6.9) | `.venv/bin/python harness/checks/door-visibility/check.py --negative-test` |
| Skeletal model culling: MDR and IQM through the Rust model cull against tr_animation.c/tr_model_iqm.c (fix-plan 6.10) | `.venv/bin/python harness/checks/skeletal-culling/check.py --negative-test` |
| Door lights: Rust against R_DlightBmodel/R_TransformDlights in tr_light.c (fix-plan 6.x) | `.venv/bin/python harness/checks/door-lights/check.py --negative-test` |
| Model level of detail: Rust against R_ComputeLOD in tr_mesh.c (fix-plan 6.x) | `.venv/bin/python harness/checks/model-detail/check.py --negative-test` |
| Live bot match: same seed twice, golden match, four faults | `.venv/bin/python harness/checks/bot-match/check.py --negative-test` |
| More bot matches: `oa_shouse` and seed 4242, skills 1 and 5, goldens, eight faults | `.venv/bin/python harness/checks/bot-match-maps/check.py --negative-test` |
| Server lifecycle: mid-match restart, intermission, map change, kick, vote, spectator follow, `sv_fps 30` multi-tick, goldens, 16 faults | `.venv/bin/python harness/checks/server-lifecycle/check.py --negative-test` |
| CTF team match: `g_gametype 4` on `oa_ctf2`, teams, flag carry/drop/return/capture, `CS_SCORES1/2`, golden, 16 faults | `.venv/bin/python harness/checks/ctf-match/check.py --negative-test` |
| Network schedule: loss, delay, reorder, duplicates, prediction misses, six faults | `.venv/bin/python harness/checks/network-schedule/check.py --negative-test` |
| Renderer scenes: fixed cameras twice, golden pictures, 18 faults (`--baseline-dist DIR` compares in full size) | `.venv/bin/python harness/checks/renderer-scenes/check.py --negative-test` |
| Upstream ioquake3 merge | `git subtree pull --prefix engine ioq3 main --squash` |

`--demo` takes a demo name in the loaded pack (default
`demo088-test1`, bundled OpenArena demo) or a path to a
`.dm_68`/`.dm_71` file (injected into MEMFS at `baseoa/demos/`;
map/assets must be in the pack, `--full` for complete OA set).
`--samples N` = state+screenshot samples, one every 30 frames.
Record/compare exit 0 = equivalent within tolerance, 1 =
divergence. CI (`.github/workflows/build.yml`) runs build, asset
guard, fetch, pack, menu/map/timedemo smoke, seeded playback
(`--samples 10`), Rust tests, and Rust guardrails on every push/PR.

## How determinism is pinned

`timedemo 1` + `fixedtime 50` (frame stepping, virtualized clock),
`+set harness_seed N` (engine `rand()` pinned, reseeded at first
demo snapshot), `+set harness_ledger 1` (state snapshot +
screenshot every 30 frames; sound events tapped at cgame trap
layer with resolved filenames). Engine hooks marked
`idtech3-wasm:` in `engine/code/qcommon/common.c` and
`engine/code/client/cl_cgame.c`. Details + remaining
nondeterminism: `docs/harness.md`.

## Steering rules (summary; full contract in docs/behavior-tree.md)

- Behavior-by-behavior strangler fig, never function-by-function.
  C code is the spec, not the template; no 1:1 port (a diff mapping
  Rust functions to C functions one-to-one goes back).
- Behavior tree is an observable-behavior contract, not an internal
  design blueprint. Rust design freedom (ECS or other; Q3 itself
  isn't ECS) as long as ledger/semantic equivalence passes.
- Equivalence is semantic, not structural: VM trap trace exact,
  simulation state with tolerance, rendering perceptual, protocol
  decoded-state. No checksums of legacy layouts.
- QVM ABI stays stable; extensions opt-in via capability
  negotiation. Architecture before performance, but design must
  extend to efficient performance without bloat (avoid ECS/enum
  traps where plain structs are better).
- Replaced C is done when the product no longer links it; the source
  stays as the reference. Renderer: built in slices, one cutover, sole
  exception to incremental substitution.
- The C Wasm build is the reference, not desktop Q3 (`OP_CVFI` rounds;
  keep it). VoIP/Mumble/AVI are ported later, not dropped.
- Thin binder only; no reaching into C globals. Validate each
  substitution (ledger + goldens + playable) before the next.
  Quirks are behavior. Every phase ends playable.
- Corpus scenarios are law and run every attempt; no new per-layer
  evals beside them. A slice whose output the corpus cannot observe
  brings a provisional check in `harness/checks/<slice>/`, rooted by
  `crates` in its `check.json` (selection by reverse dependency;
  `c_only` + `paths` only for a check covering only C), with an
  `expires` date to retire it into the corpus or renew it. See
  `docs/harness.md`.

## Rules

- Attempts do not edit the gate (`harness/`, `loop/`,
  `tools/profile.py`, `tools/check-no-assets.sh`); the loop rejects
  such diffs. See `loop/README.md`, "Gate integrity".

- No game data in the repo: no pk3s/zips/bundles/large files.
  Assets and demo files are fetched/sourced externally into
  gitignored `dist/` / `harness/out/`, never committed. Sole
  exception: documentation screenshots `docs/images/*.jpg|png`
  ≤256KB. Guard: `tools/check-no-assets.sh` (pre-commit + CI).
- Harness uses the minimal pack (~28MB) by default, not the full
  OpenArena set. Gameplay asset loading direction: IDBFS cache +
  fetch-on-demand, not preload.
- Keep `README.md` current (status, screenshots, harness design,
  principle) when behavior/status changes.

## End state and seams (Ryan, 2026-12-22)

No legacy C in the product, the Rust engine built the right way, and
`binder/` deleted with `seams.toml` empty. Seams remain only where
natural: the QVM trap boundary, the host/platform boundary, and
file-format boundaries. A seam that exists only because of slice
progression order is debt with a named removal slice or cutover;
prefer deleting seams and completing cutovers over opening new
slices in nearly-whole systems. Each cutover re-evaluates the
assembled Rust design and removes binder-only types and modules.

## Steering redesign: big swings (Ryan, 2026-12-23)

Vocabulary, use it exactly. **Contract** is the outside-world surface:
QVM traps, host/platform calls, file formats, and subsystem interfaces
that survive as Rust-internal API. Contract is permanent, is not debt,
and is not counted against us. **Seam** is only the internal scaffolding
inside a subsystem C still owns: the engine entry point, frame loop, and
state are C, and C calls out into Rust for decisions. Every seam is debt,
names the cutover that deletes it, and the end state is zero seams.
The test: if the engine entry point were Rust tomorrow, would this
crossing still exist? Yes means contract; no means seam. In
`binder/seams.toml` each entry carries `kind = "contract"` or
`kind = "seam"`; the ledger keeps both because both cross the binder
today, but only seams are debt. Seam count is a reported diagnostic,
never a gate: Ryan rejected a static seam ratchet/budget on 2026-12-23
because a guard on the count incentivizes gaming it (mega-seams,
reclassification) instead of doing ownership moves.

A slice is an **ownership move**: state ownership moves to Rust, the C
path unlinks, and the carrying seams are deleted in the same diff.
Decision-helper slices (C keeps state, Rust answers questions) are done.
Size work at subsystem ownership, biggest swings per commit. Recent loop
diffs were only about 32% Rust, the rest harness/binder/shim/loop
scaffolding; that ratio is the failure mode. Verification is corpus by
default (scenarios are law); a new differential check only when the
corpus cannot observe the behavior, calling Rust crates natively, never
binder symbols, with a real expiry. Attempts cannot edit gate code, so
corpus gaps are operator queue items, not a reason to add a check.

Sequence: renderer cutover (Neon campaign, in flight) first; then
cvars/commands/console core BEFORE the server cutover; server
connectionless path; server cutover; client host; botlib; Emscripten
removal; binder zero. Open Ryan decisions, do not decide in passing:
botlib full Rust port (about 32k lines C) vs declared C exception, and
the operator `--allow-gate-changes` pass repointing existing checks off
binder symbols. Work is shaped by the operator-seeded swing queue in
`loop/queue.toml`; cost ranking alone can never surface deletions.
Swing attempts are multi-hour and resumable. Rescue rates were equal
for Opus (29%) and Sonnet (28%): rescues are plumbing, not capability,
so model policy follows task shape, not rescue fear.
