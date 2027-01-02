# AGENTS.md

Cheat sheet for agents working in this repo. Read this first, then
`docs/architecture.md` for the subsystem contracts. Steering rules
are in this file; there is no separate plan or behavior-tree doc.

## What this is

A Rust-compatible QVM engine: Rust rewrite of id Tech 3 (from
ioquake3) respecting the QVM ABI, so existing QVM modules and pk3
content packs run unmodified. End goal: self-contained WebAssembly
with zero external dependencies — no Emscripten runtime or big
bloaty libraries for one/two functions in the final Wasm
(Emscripten is Phase 0 scaffolding only); idiomatic small Rust
crates (itertools etc.) are fine, don't reinvent, but every
dependency must earn its size/complexity. Assets are user-supplied
or fetched separately, never bundled. Wasm and JS size are reported
numbers, never a failing guardrail (Ryan, 2026-12-24: nuke the size
budget in general, all campaigns). Nothing blocks a merge or needs a
raise decision because of size; do not shrink code to fit a ceiling
that no longer exists. Principle and how to build and run it:
`README.md` (keep it current truth, screenshots in `docs/images/`).
No project state in the repo: no status, progress, campaign, attempt,
milestone, backlog, or benchmark-ledger docs. Git history and PRs are
the record. Repo docs state current truth only: contracts,
architecture, and how-to.

File an issue for everything: bugs, tasks, and defects are tracked as
GitHub issues, never in repo files. Each campaign is an issue, and
campaign slices can be sub-issues of the campaign issue. Bugs get
their own issues; a bug issue may reference the campaign issue it
came from, but does not need to be a sub-issue of it.

## Layout

- `engine/` — ioquake3 squashed subtree. Keep our changes small and
  marked `idtech3-wasm:` so subtree pulls merge cleanly. Anything
  that can live outside the engine goes in `web/`, `tools/`, or
  `harness/`.
- `rust/` — Cargo workspace of the Rust engine. Crates appear only with
  their first slice; layout, dependency and interface rules:
  `rust/README.md`. rustc is pinned in `rust/rust-toolchain.toml`
  (guest and check-shim crates symlink to it). The product is the
  raw `wasm32-unknown-unknown` host-web module plus the hand-written
  JS shell in `web/`; `tools/build.sh` builds it into `dist/`.
  Test instrumentation is never in the product: the `harness`
  cargo feature (ledger, transcripts, virtual clock, network
  schedule, scenes, fault injection) and the hooked page
  `web/raw-debug.html` exist only in the debug build,
  `tools/build.sh --debug` into `dist-debug/` (packs linked to
  `dist/`), which every harness script, check, corpus session and
  gate step runs against. The product guardrail rejects harness
  markers in the product module and test hooks in its page. No
  Emscripten, SDL, binder, or C is linked into the product; the
  product guardrail proves every linked object is a Rust codegen
  unit. Emscripten remains only as a local setup dependency for
  the differential checks' C reference arms and for building the
  frozen all-C reference from history (corpus S1 bootstrap).
- `web/` — embedding page + JS API (the consumer contract).
- `harness/` — event ledger, seeded playback, equivalence checks.
  `smoke.py` = smoke + seeded self-check; `playback.py` =
  record/compare CLI. Design: `docs/harness.md`, usage:
  `harness/README.md`.
- `docs/` — architecture.md, harness.md, coverage.md (which behavior
  is checked by what; UNKNOWN there means unchecked, not dead code),
  perf.md, botlib-architecture.md, qvm-opcodes.md, tutorials/, tools/.
- `tools/` — setup/build/fetch/pack/guard scripts (below).
- `loop/` — gate, corpus, and profile machinery, plus the dormant
  eval-loop agent runner. The runner is not live: campaigns replaced
  it, and nothing should launch it or advertise it as the way work
  happens. The live surface is `python3 -m loop evaluate`,
  `gate-regress`, and `corpus`, which CI and `tools/corpus.py` use.
  Design: `loop/README.md`.
- `dist/` — product build output + fetched assets (gitignored).
- `dist-debug/` — debug build output, the harness's target
  (gitignored; never deployed).
- `harness/out/` — ledgers, goldens, screenshots, console logs
  (gitignored). Recorded ledger dirs live wherever `--out` points;
  by convention `harness/out/<name>/` containing `ledger.jsonl`,
  `screenshots/`, `meta.json`, `console.log`.

## Code search

ripgrep is installed at `~/.local/bin/rg`. Prefer `rg -n` over
`grep`/`find` for code search, and cap output (e.g.
`~/.local/bin/rg -n PATTERN dir | head -n 100`) so a broad match does
not flood context. Narrow with `-g 'GLOB'` or `-t rust` rather than
widening the pattern.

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
| Build raw product to Wasm -> `dist/` | `./tools/build.sh` |
| Build debug build (harness feature, hooked page) -> `dist-debug/` | `./tools/build.sh --debug` |
| Sanity: cheap rules before every commit (`--quick`, `--baseline SHA`) | `./tools/sanity.py` |
| Rust crate tests (native; compare with the C sources) | `(cd rust && cargo test)`, plus `cargo test -p idt3-runtime -p idt3-host-web --features harness` |
| Rust guardrails: source checks | `python3 tools/check-rust-guardrails.py source` |
| Rust guardrails: built product (after `build.sh`) | `python3 tools/check-rust-guardrails.py product` |
| Review triggers: symptoms of a 1:1 port (not a CI step: a finding starts a review, it is not a failure) | `python3 tools/check-review-triggers.py --range main --c-ref engine/code/qcommon/huffman.c` (no arguments: all Rust code; exit 1 = flagged, not proof) |
| Rust guardrails and review triggers: tests with seeded violations | `python3 -m unittest discover tools/tests -v` |
| Fetch OpenArena assets -> `dist/baseoa/` | `./tools/fetch-assets.sh` |
| Build minimal harness pack | `python3 tools/make-harness-pack.py` |
| End-to-end scenarios and core journeys (setup: "End-to-end tests") | `.venv/bin/idt3-e2e harness/e2e/games/openarena`, `.venv/bin/python harness/e2e/journey.py --journeys` |
| Resource E2E: heap, residency and range-read bounds at the menu and in a map (the `resources` checks of the repeatable journey), and cold vs warm boot over one OPFS | `.venv/bin/python harness/e2e/journey.py --tier repeatable`, `.venv/bin/python harness/e2e/warm_boot.py` |
| Serve / play in browser | `python3 -m http.server -d dist 8000` |
| Smoke: menu boot + screenshot | `.venv/bin/python harness/smoke.py` |
| Smoke: map load | `.venv/bin/python harness/smoke.py --map aggressor --wait-frames 1200` |
| Smoke: demo timedemo | `.venv/bin/python harness/smoke.py --timedemo --wait-frames 600` |
| Smoke: full 366MB asset set | `.venv/bin/python harness/smoke.py --full` |
| Seeded playback self-check (same build twice, diff) | `.venv/bin/python harness/smoke.py --seeded-playback --seed 1337 --samples 20` |
| Manual stepping self-check: real input driven twice under `?step=manual`, probes diffed, plus a negative control | `.venv/bin/python harness/smoke.py --manual-stepping` |
| Record golden ledger | `.venv/bin/python harness/playback.py record --demo demo088-test1 --seed 1337 --samples 20 --out harness/out/golden` |
| Record from demo file (pluggable) | `.venv/bin/python harness/playback.py record --demo ~/demos/match.dm_71 --seed 42 --full --out harness/out/match-golden` |
| Compare two builds, same demo+seed | `.venv/bin/python harness/playback.py compare --demo demo088-test1 --seed 1337 --baseline-dist dist-main --candidate-dist dist --out harness/out/compare` |
| Harness UI: baseline vs candidate frame-by-frame | `python3 harness/ui_server.py` then open http://localhost:8940/ (step 1/10/30, auto-run+speed, state diff; `--baseline-dist`/`--candidate-dist` to choose builds) |
| Diff two recorded ledgers | `.venv/bin/python harness/playback.py compare-ledgers harness/out/golden harness/out/compare/candidate` |
| Asset guard (also CI + pre-commit) | `./tools/check-no-assets.sh` (`--staged` for staged files) |
| Enable pre-commit hook (once per clone) | `git config core.hooksPath .githooks` |
| Gate current branch vs main (loop machinery) | `python3 -m loop evaluate` |
| Replay past verdicts + mutants through the gate (operator) | `python3 -m loop gate-regress [--only ID ...]` |
| Corpus t0 goldens: record once from the reference / verify (operator) | `python3 -m loop corpus record` / `python3 -m loop corpus verify` |
| Loop machinery tests | `python3 -m unittest discover loop/tests -v` |
| QVM runtime: Rust against the C interpreter | `.venv/bin/python harness/checks/qvm-runtime/check.py --negative-test` |
| Snapshot codec: Rust against msg.c and huffman.c | `.venv/bin/python harness/checks/snapshot-codec/check.py --negative-test` |
| Sound: Rust against the C software mixer | `.venv/bin/python harness/checks/sound/check.py --negative-test` |
| Material scripts: Rust against tr_shader.c | `.venv/bin/python harness/checks/material-scripts/check.py --negative-test` |
| Impact marks: Rust against tr_marks.c | `.venv/bin/python harness/checks/impact-marks/check.py --negative-test` |
| Light sampling: Rust against tr_light.c | `.venv/bin/python harness/checks/light-grid/check.py --negative-test` |
| Model tags and bounds: Rust against tr_model.c | `.venv/bin/python harness/checks/model-tags/check.py --negative-test` |
| Picture files: Rust against tr_image_*.c and puff.c | `.venv/bin/python harness/checks/image-files/check.py --negative-test` |
| Material definitions: Rust against ParseShader in tr_shader.c | `.venv/bin/python harness/checks/material-parse/check.py --negative-test` |
| Material catalog & compilation: Rust against tr_shader.c | `.venv/bin/python harness/checks/material-catalog/check.py --negative-test` |
| World visibility: Rust against R_MarkLeaves/R_RecursiveWorldNode in tr_world.c | `.venv/bin/python harness/checks/world-visibility/check.py --negative-test` |
| Door and platform visibility: Rust against R_AddWorldSurface/R_AddBrushModelSurfaces in tr_world.c | `.venv/bin/python harness/checks/door-visibility/check.py --negative-test` |
| Skeletal model culling: MDR and IQM through the Rust model cull against tr_animation.c/tr_model_iqm.c | `.venv/bin/python harness/checks/skeletal-culling/check.py --negative-test` |
| Door lights: Rust against R_DlightBmodel/R_TransformDlights in tr_light.c | `.venv/bin/python harness/checks/door-lights/check.py --negative-test` |
| Model level of detail: Rust against R_ComputeLOD in tr_mesh.c | `.venv/bin/python harness/checks/model-detail/check.py --negative-test` |
| Live bot match: same seed twice, golden match, four faults | `.venv/bin/python harness/checks/bot-match/check.py --negative-test` |
| Cbot instrument match (profiling build only: `IDT3_CBOT=1 ./tools/build.sh` first; default distribution build excludes cbot and the check fails up front on it) | `.venv/bin/python harness/checks/cbot-match/check.py --negative-test` |
| More bot matches: `oa_shouse` and seed 4242, skills 1 and 5, goldens, eight faults | `.venv/bin/python harness/checks/bot-match-maps/check.py --negative-test` |
| Server lifecycle: mid-match restart, intermission, map change, kick, vote, spectator follow, `sv_fps 30` multi-tick, goldens, 16 faults | `.venv/bin/python harness/checks/server-lifecycle/check.py --negative-test` |
| CTF team match: `g_gametype 4` on `ps37ctf2`, teams, flag carry/drop/return/capture, `CS_SCORES1/2`, golden, 16 faults | `.venv/bin/python harness/checks/ctf-match/check.py --negative-test` |
| Network schedule: loss, delay, reorder, duplicates, prediction misses, six faults | `.venv/bin/python harness/checks/network-schedule/check.py --negative-test` |
| Connectionless lobby: routing, challenges, rcon, bans judgment vs C reference arms | `.venv/bin/python harness/checks/connectionless/check.py --negative-test` |
| Operator commands: status, seat lookup, chat, kicks, ban-by-number, map orders/restart vs C bodies (crates-native, expires 2027-01-22) | `.venv/bin/python harness/checks/status-table/check.py --negative-test` (likewise seat-lookup, console-chat, kicks, kicknum, bannum, map-orders, map-restart) |
| Downloads and purity vs C bodies (crates-native, expires 2027-01-22) | `.venv/bin/python harness/checks/download-requests/check.py --negative-test` (likewise pure-clients) |
| Ban list, ban file, ban listing over Lobby::bans (crates-native, expires 2027-01-22) | `.venv/bin/python harness/checks/ban-list/check.py --negative-test` (likewise ban-file, ban-listing) |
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

## End-to-end tests

`idt3-e2e` (the package in `harness/e2e/`, installed by
`tools/setup.sh`) plays scenarios in a real browser (Firefox under
xvfb) with real Playwright mouse and keyboard events. Run it after
any change a player could see or feel: input, menus, rendering,
loading, memory, the shell or the page. Unit tests, corpus sessions
and checks do not cover this: they set the game up through test
hooks and skip the player's path.

Setup, in this order. `./tools/setup.sh` comes first (rerun it if
`.venv/bin/idt3-e2e` is missing), then:

```sh
./tools/build.sh && ./tools/build.sh --debug
./tools/fetch-assets.sh                    # OpenArena packs -> dist/baseoa/
python3 tools/make-harness-pack.py         # test pack; rebuild if older than its script
python3 harness/e2e/maps/build_maps.py t_move t_items t_arsenal t_hazard
python3 harness/e2e/maps/build_maps.py t_duel t_gallery --aas
.venv/bin/idt3-e2e harness/e2e/games/openarena            # everything
.venv/bin/idt3-e2e harness/e2e/games/openarena jump boot  # by name
.venv/bin/python harness/e2e/journey.py --journeys        # core journeys, below
```

Baking maps needs `q3map2` and `bspc`, which are not in this repo
or in apt: `harness/e2e/maps/README.md`, "Baking", says how to get
them (`$Q3MAP2`/`$BSPC` point at them). Run both runners; each
takes well over ten minutes in the software renderer.

| Tier | Build | Scenarios | Verdict from |
|---|---|---|---|
| mechanics | `dist-debug/`, fixed frames, test maps | jump, move, health, quad, pickup, fire, death, frag, match-end, pause, menu-capture, free-mouse, steady-state (per-frame work counts in a bot match on `oa_dm1`) | a demo recorded around the play; steady-state: debug counters |
| graphics | `dist-debug/` | gallery, menus, in-game-menu | golden screenshots from the C reference build |
| journeys | `dist/`, real time, fresh profile | boot, start-match, map-load, menu-mouse, menu-sound, leave-and-replay, preferences, game-speed, chat | canvas pixels, console, page errors, pointer lock, the audio sent to the speakers |

- The package (`harness/e2e/idt3e2e/`) knows the engine only. A
  game is a directory, here `harness/e2e/games/openarena/`:
  `game.json` (paths, numbers, menus, status bar, goldens) and
  `scenarios/*.py`. See `harness/e2e/idt3e2e/README.md`.
- Test maps and their bake tools: `harness/e2e/maps/README.md`.
- Artifacts are in `harness/out/e2e-framework/openarena-<name>/`:
  screenshots, demos, `console.log`, `results.json`, and for a
  failed golden the expected, actual and difference pictures.
  Look at the pictures before trusting any explanation.
- The live probe steers a debug run (walk until there). It is never
  a verdict.
- Goldens are committed under `games/<game>/goldens/`. Re-record
  only when the reference or a map changes: `--record-goldens`
  (needs the reference build, `loop/reference.json`). It is looked
  for in this checkout's `loop/.gate-cache/reference-dist`; from a
  worktree without one, pass `--reference DIR`. Comparing needs no
  reference.
- A new player-visible bug gets a scenario check that fails first,
  before the fix. A failing check is never loosened to get green.

### Core journeys (the older runner)

`harness/e2e/journey.py` is still here for what `idt3-e2e` does not
cover on the shipped build yet: move, fire, die and respawn, pause
and scoreboard. `journey.py --journeys` runs the core journeys;
without it, `journey.py` runs only the two-tier journey in the
table.

| Tier | Build | Command | What it checks |
|---|---|---|---|
| shipped | `dist/` (product, `./tools/build.sh`) | `.venv/bin/python harness/e2e/journey.py` | real time, full pack set, fresh profile; only what a browser sees: canvas pixels (not blank, not mostly white, changed after a click), the console (no missing images that are in the packs), page errors, pointer lock, the canvas cursor style, game speed against real time (the angle a held turn key moves the picture) |
| repeatable | `dist-debug/` (`./tools/build.sh --debug`) | `.venv/bin/python harness/e2e/journey.py --tier repeatable` | the same journey on fixed frames under manual stepping, plus probe assertions: the UI cursor as drawn, menu, session state, map, heap ceiling |

- Both tiers run the viewport matrix 800x600@1, 1600x900@1 and
  1280x720@2. Use `--viewport 800x600@1` (repeatable) for a quick
  run. The full set takes minutes per viewport.
- Each check prints `[phase] check: pass|FAIL detail`. The run ends
  with a summary listing the failing phases (boot, grab, navigate,
  load). Exit 0 means every check passed.
- Artifacts are in `harness/out/e2e/<tier>-<viewport>/`:
  screenshots per step, `console.log`, `results.json`. Look at the
  screenshots before trusting any explanation of a failure.
- Journeys are data: `harness/e2e/scenarios/<tier>-journey.json`.
  Steps are `{"do": ...}` (boot, hover, click_canvas, ui_point,
  ui_click, key, wait_frames, wait_log, screenshot, and in the
  repeatable tier only, exec and wait_probe). Checks are
  `{"check": ...}` (screen, screen_changed, console_clean,
  cursor_hidden, pointer_locked, turn_speed, and in the repeatable tier only,
  probe, cursor_at, heap).
- Menu points are q3_ui 640x480 coordinates, taken from
  `engine/code/q3_ui/*.c`. `ui_point` releases the lock and moves
  the pointer onto the spot where the menu draws that point: an
  unlocked menu cursor is under the pointer (PointerAt). The
  mouse is taken with a click in the title band. In the
  repeatable tier, check the aim with `cursor_at` before trusting
  a click.
- Core journeys are one file per player task in
  `harness/e2e/journeys/` (opening steps shared from `parts/`), each
  on a fresh profile against the shipped build: `journey.py
  --journeys` runs all, `--journey NAME` one, `--video` records each.
  They are the blackbox contract a port of the game code must keep:
  real input only, and verdicts from canvas pixels (status bar
  numbers are read by `harness/e2e/hud.py`), the console and page
  errors. No probe, no engine or guest internals. They assume
  OpenArena's content.
- A new player-visible bug gets a journey step that fails first,
  before the fix. A failing check is never loosened to get green.
- Custom drivers: `harness/smoke.py`
  `run_engine(args, cmds, dist, drive=fn)` hands `fn` a `ManualPage`
  (`step`, `step_until`, `press`, `mouse_to`, `exec`, `probe`).
  Manual stepping and the probe are documented in `docs/harness.md`.

## How determinism is pinned

`timedemo 1` + `fixedtime 50` (frame stepping, virtualized clock),
`+set harness_seed N` (engine `rand()` pinned, reseeded at first
demo snapshot), `+set harness_ledger 1` (state snapshot +
screenshot every 30 frames; sound events tapped at cgame trap
layer with resolved filenames). Engine hooks marked
`idtech3-wasm:` in `engine/code/qcommon/common.c` and
`engine/code/client/cl_retained.c` (the cgame trap/ledger legs;
`cl_cgame.c` is retained reference only, not built since M7.3).
Details + remaining
nondeterminism: `docs/harness.md`.

## Steering

Goal: no legacy C in the product and the Rust engine built the
right way. The binder is deleted; progress is behavior owned by
Rust subsystems with the scaffolding gone in the same diff.

- Behavior-by-behavior, never function-by-function. C is the spec,
  not the template; no 1:1 port. The behavior tree is an
  observable-behavior contract, not an internal design blueprint:
  Rust design is free as long as equivalence passes; ECS, arena, and slotmap crates are banned (`rust/README.md` Storage), and a hand-written equivalent is for review to catch.
- Work is an ownership move: state ownership moves to Rust, the C
  path unlinks, and the scaffolding that carried the split is
  deleted in the same diff. Size work at subsystem ownership, the
  biggest swing that can be verified. C keeping the state while
  Rust answers decision questions is not progress.
- **Contract** is the outside-world surface: QVM traps,
  host/platform calls, file formats, subsystem interfaces that
  survive as Rust-internal API. Contract is permanent and is not
  debt. **Seam** is scaffolding inside a subsystem C still owns:
  the entry point, frame loop, and state are C, and C calls into
  Rust for pieces of its own job. Seams are debt, each names the
  cutover that deletes it, and the end state is zero. Test: if the
  engine entry point were Rust, would this crossing still exist?
  Yes is contract, no is seam.
- Equivalence is semantic, not structural: VM trap trace exact,
  simulation state with tolerance, rendering perceptual, protocol
  decoded-state. Quirks players can observe are behavior. The C
  Wasm build is the reference, not desktop Q3.
- QVM ABI stays stable; extensions opt-in via capability
  negotiation. Architecture before performance, but the design must
  extend to efficient performance without bloat.
- Every slice summary answers four questions: what can a player,
  guest, or peer observe; which C structures were not carried over
  and what replaced them; which quirks were kept and which test
  covers each; which C files left the product build. No real answer
  to the second question means the slice goes back. The gate does
  not reject an empty answer; sending a slice back is the
  reviewer's decision.
- Corpus scenarios are law and run every attempt; verification is
  corpus by default, with no new per-layer evals beside them. A
  check in `harness/checks/<slice>/` is for behavior the corpus
  cannot observe: it calls Rust crates natively, declares `crates` in `check.json` for scoped selection,
  and carries an `expires` date. A corpus gap is recorded in the slice summary, not worked
  around by editing gate code. See `docs/harness.md`.
- Replaced C is done when the product no longer links it; the
  source stays as reference. Each cutover re-evaluates the
  assembled Rust design and removes transition-only types and modules.
  VoIP/Mumble/AVI are ported, not dropped. Every phase ends
  playable.

## Rules

- Slices do not edit the gate (`harness/`, `loop/`,
  `tools/check-no-assets.sh`) to make themselves
  pass. Harness and check fixes must prove they tighten or
  faithfully restore behavior, with negative-test evidence; never
  loosen a standard to get green. See `loop/README.md`,
  "Gate integrity".

- No game data in the repo: no pk3s/zips/bundles/large files.
  Assets and demo files are fetched/sourced externally into
  gitignored `dist/` / `harness/out/`, never committed. The two
  exceptions, each ≤256KB a file: documentation screenshots
  `docs/images/*.jpg|png`, and end-to-end golden screenshots
  `harness/e2e/games/*/goldens/*.jpg`. Guard:
  `tools/check-no-assets.sh` (pre-commit + CI).
- Harness uses the minimal pack (~28MB) by default, not the full
  OpenArena set. Gameplay asset loading: OPFS cache + fetch-on-demand,
  not preload.
- Keep `README.md` and guidance docs current truth (what it is, how
  to build and run it, contracts) when behavior changes. Do not add
  project state: no status or progress narration, decision logs,
  task lists, or benchmark ledgers in the repo.
