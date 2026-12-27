# idtech3-wasm

**Building a Rust-compatible QVM engine**: a Rust rewrite of the
id Tech 3 engine (starting from [ioquake3](https://ioquake3.org/))
that respects the QVM ABI, so existing QVM game modules (game /
cgame / ui) and pk3 content packs run unmodified on the new engine.
Backwards-compatible core, opt-in extensions (higher entity caps,
swappable physics, extra syscalls via capability negotiation) for
new content packs. One engine build, many shooters.

**End goal: runs in WebAssembly with zero external dependencies.**
A self-contained Wasm module plus a small JS embedding API (canvas,
input, pk3 loading, datagram transport callback) — no external
runtime dependencies, no server required. That includes the final
Wasm itself: no Emscripten runtime and no big bloaty libraries
pulled in for one or two functions (Emscripten is Phase 0
scaffolding for the C engine, not part of the end state).
Idiomatic small Rust crates (itertools and the like) are fine —
don't reinvent what a tight crate already does well — but every
dependency has to earn its size and complexity. Game assets are
never bundled: they are user-supplied or fetched separately
(OpenArena's free assets are the default pack), loaded lazily on
demand rather than preloaded.

The rewrite is a strangler fig, behavior by behavior, not a
function-by-function port: the C engine is the spec, and each Rust
subsystem must prove semantic equivalence against it in the
validation harness before it replaces the original. See
[docs/behavior-tree.md](docs/behavior-tree.md) for the steering
contract and substitution order.

![Seeded demo playback, in-engine screenshot from the harness](docs/images/seeded-playback.jpg)

*OpenArena demo playback in the Wasm engine, captured in-engine by
the seeded-playback harness (frame 300 of demo088-test1).*

## Status

Phase 0: original ioquake3 engine in Wasm (Emscripten, WebGL2),
booting OpenArena headless and in browser, with a repeatable
validation harness. Verified 2026-12-19, locally and in CI:

- Menu / map / timedemo smoke: boot, load map, play demo, capture
  in-engine screenshot, verify non-black.
- Seeded deterministic playback: two runs of the bundled demo,
  seed 1337, 600 frames — 4,228 ledger events each (20 state
  snapshots, 4,208 sound events), **0 ledger differences**, all 20
  screenshot pairs identical (mean|diff| 0.000).

- **First behavior in Rust: the QVM runtime.** `rust/qvm` verifies and runs
  the game, cgame, and ui guests; the C interpreter is no longer linked.
  Transcripts recorded from the C build replay exactly, down to guest
  memory. It eliminates 18.3% of the legacy engine's executed instructions
  on the seeded demo (`harness/checks/qvm-runtime/`).
- **Second: the snapshot codec.** `rust/netcode` reads and writes every
  message; `msg.c` and `huffman.c` are no longer linked. It gives the same
  bytes and states as the C code on ten demos and on generated and damaged
  messages (`harness/checks/snapshot-codec/`). The Huffman tree that C
  trained at every start is now a constant table. With both behaviors, 51%
  of the legacy engine's executed instructions are gone on the seeded demo.
- **Phase 5: pk3 files, collision, and sound** (`rust/vfs`, `rust/collision`,
  `rust/audio`), each compared with the C code by its own check in
  `harness/checks/`. Sound is now mixed in software by Rust, checked sample by
  sample against id's software mixer. The C build played through OpenAL
  by default, so positional sound is not identical to it.
- **Phase 6, first part: material scripts** (`rust/render`). Rust checks the
  `.shader` files and finds the definition of a material; parsing it and all
  drawing are still C. C searched every script again for each name without a
  definition. Now 78% of the legacy engine's executed instructions are gone on
  the seeded demo.
- **Phase 6, values for guests:** impact marks, the light at a point, and the
  tags and size of models (`rust/render`). These draw nothing, so they replace C
  now. Drawing follows in one cutover.
- **Phase 6, world visibility** (`rust/render`). Which map surfaces a view
  draws (PVS, areas, frustum, face culling, light and shadow bits) is Rust;
  `R_MarkLeaves` and `R_RecursiveWorldNode` are no longer linked. C still draws
  what Rust selects. Checked through the renderer-scenes golden pictures.
- **Phase 6, picture files** (`rust/formats`). PNG, TGA, PCX, and BMP decoding
  replace `tr_image_png.c`, `tr_image_tga.c`, `tr_image_pcx.c`,
  `tr_image_bmp.c`, and `puff.c` (PVR and JPEG decoding followed; the JPEG encoder stays C), checked pixel for pixel
  against the C readers (`harness/checks/image-files/`). With Phases 4–6.5,
  79.216% of the legacy engine's executed instructions are eliminated on the
  seeded demo (measured at `a7f72c1`).
- **Phase 6, first slice of the cutover: reading material definitions**
  (`rust/render`). Rust turns a definition into a material: stages, blending,
  waves, deforms, sky, fog, draw order, and every warning. It gives the same
  result as the C parser on all definitions in the OpenArena packs and on
  42,000 generated ones (`harness/checks/material-parse/`). **It is not in the
  product:** the game still parses and draws with C until the cutover, so the
  number above does not change.
- **What that number is not:** 79% of the game. It counts the instructions that
  one demo playback executes, and a demo runs no server, bots, or prediction.
  What is checked at all, and what is still unknown, is listed by behavior in
  [docs/coverage.md](docs/coverage.md).
- **Live bot match in the gate** (`harness/checks/bot-match/`): four bots and a
  scripted player for two minutes of game time. The same seed gives the same
  ledger twice, byte for byte: usercmds, bot goals, entities, guest memory,
  packets. One lost packet or one bot command turned by a degree is noticed.
- **More bot matches** (`harness/checks/bot-match-maps/`): `oa_shouse` (lava
  deaths, moving platforms) and `aggressor` with another seed, bot skills 1 to
  5, one minute each, each with its own golden.
- **CTF team match** (`harness/checks/ctf-match/`): `oa_ctf2` is included in
  the default minimal harness pack (`tools/make-harness-pack.py`), and a
  3,000-tick `g_gametype 4` match with 5 bots across Red/Blue plus a scripted
  local player checks team assignment, flag bases, carrying, drops, touch and
  timeout returns, capture scoring, `CS_SCORES1`/`CS_SCORES2` and
  `CS_FLAGSTATUS` dumps, determinism across runs, golden milestones, and 16
  injected faults (~4m03s). Other team modes (TDM, tournament, Team Arena / OA
  modes) stay `UNKNOWN`.
- **Server lifecycle check** (`harness/checks/server-lifecycle/`): a 900-tick
  single-session match exercising spectator follow/rejoin, mid-match
  `map_restart 0`, `fraglimit` intermission -> automatic map change
  (`aggressor` -> `oa_shouse`), direct `kick`, and `callvote kick`, plus a
  440-tick `sv_fps 30` / `fixedtime 50` multi-tick scenario, each byte-identical
  across runs, golden-compared, and checked with 16 injected faults (~2m52s).
  `reconnect` stays `UNKNOWN` (needs a separate server process).
- **Network schedule check** (`harness/checks/network-schedule/`): a 23 s live
  bot match under seeded loopback drop, delay, reorder, and duplicate in both
  directions (`sv_net_harness.c`), checking prediction misses during impairment,
  queue drain and post-settle convergence, determinism, and six injected faults.
  Fragments during impairment, reliable overflow, timeouts, and rate limits
  stay `UNKNOWN` in [docs/coverage.md](docs/coverage.md).
- **Renderer scenes in the gate** (`harness/checks/renderer-scenes/`): 56 fixed
  scenes on both test maps and a generated one (fog, portals, mirrors, sky,
  deforms, terrain, models, effects), compared with pictures of the C renderer.
- **The renderer is Rust** (2026-12-23, branch `render-cutover-neon`).
  `rust/render` draws everything with WebGL2 behind `refexport_t`: 2D,
  BSP world with lightmaps, curves, materials and deforms, sky, fog,
  portals and mirrors, marks, MD3/MDR/IQM models, sprites, beams, dynamic
  lights, projection shadows. `renderergl2` (36,891 lines of C) is no longer
  linked; `tr_rust.c` is the whole C side. All 56 renderer scenes match the C
  renderer at full size, the corpus sessions pass, and the C renderer's
  post-processing chain was never active on WebGL2 (no framebuffer objects
  there), so it was dropped for parity, not ported. One upstream bug was
  corrected rather than copied: an out-of-range portal drawn twice. Details:
  [docs/render-cutover-progress.md](docs/render-cutover-progress.md).

![OpenArena menu drawn by the Rust renderer](docs/images/rust-renderer-menu.jpg)
![Live play on aggressor drawn by the Rust renderer](docs/images/rust-renderer-aggressor.jpg)

*Menu and live play on `aggressor`, drawn by the Rust renderer,
in-engine screenshots from the smoke harness.*
- **The server is Rust** (2026-12-24, server campaign M2-M4).
  `rust/server` owns seats, snapshots, downloads, purity, operator
  commands, and the lobby; `runtime::ServerHost` owns the game VM,
  trap dispatch, spawn/shutdown sequences, and frame order behind
  nine binder entries and a C shim (`sv_rust.c`, botlib adapter
  `sv_bot_rust.c`). The nine C server files and their 56
  decision-helper seams are deleted (seams 366 -> 310); the flip
  added 42 crossings, each with a later removal phase. Bot matches,
  CTF, lifecycle, and network-schedule ledgers match their goldens
  and same-seed runs are byte-identical. Details:
  [docs/server-campaign-progress.md](docs/server-campaign-progress.md).

![Bot match, C server left and Rust server right](docs/images/compare-server-bot-match.jpg)
![status console, C server left and Rust server right](docs/images/compare-server-status.jpg)

*Left: pre-flip baseline dist (C server). Right: current build
(Rust server). Same harness pack, seed 1337, `aggressor`, bots
Angelyss and Beret after 1200 fixed-time frames; the bot-match
frames are byte-identical. Menu and map comparisons:
`docs/images/compare-server-menu.jpg`,
`docs/images/compare-server-aggressor.jpg`.*
- **The client is Rust** (2026-12-25, client campaign M5-M8,
  Phase 7.2). `rust/client` owns connection/session state, snapshot
  parse, input and usercmd generation, downloads, demo state, and
  the server browser; `runtime::ClientHost` owns cgame dispatch,
  screen orchestration, and client frame order behind the
  `cl_rust.c` shim. It is the only product client: the ten C client
  and transport files (`cl_main.c`, `cl_parse.c`, `cl_input.c`,
  `cl_net_chan.c`, `cl_cgame.c`, `cl_scrn.c`, `cl_keys.c`,
  `net_chan.c`, `net_ip.c`, `msg_rust.c`) left the build at M7.3 and
  their source stays in the tree as reference, not built. There is
  no flag and no C fallback. What C remains is two retained
  adapters with named later owners: `cl_retained.c` (8.1 key
  bindings/console/UI surface, 8.3 VoIP/Mumble, 8.4 video commands,
  Phase 9 mirrors/renderer/harness) and `net_retained.c` (Phase 9
  platform sockets/DNS, loopback, packet dispatch and routing of
  composed datagrams). Channel sequencing and message parsing are
  Rust (`rust/netcode`), including the server seat channels.
  Crossings in the harness/reference build: 316 seams in
  `binder/seams.toml` (16 feature-gated), 155 retired C sources
  in `binder/retired.toml`. `cl_cin.c` and
  `cl_console.c` left the build at the E2 deletion verdict; the
  Rust cinematic player and ConsoleUi answer through the shim.
  `cl_ui.c` stays until the UI guest lifecycle lands.
  Corpus S1-S7 pass on the product build; S8 fails only the known
  virtual-clock subcheck. Details:
  [docs/client-campaign-progress.md](docs/client-campaign-progress.md).

![OpenArena menu on the Rust client](docs/images/rust-client-menu.jpg)
![Live play on aggressor on the Rust client](docs/images/rust-client-map.jpg)

*Menu and live play on `aggressor`, Rust client and Rust renderer,
in-engine screenshots from the smoke harness after the M7.3
deletion.*
- **The shipped product is the raw Rust module** (2026-12-26 entry
  flip, E5 corpus re-rooting in progress). `tools/build.sh` builds
  `dist/host_web.wasm` plus the hand-written `dist/host.js` shell;
  no Emscripten, SDL, or binder code is in that artifact. The
  binder (`binder/`) links only the harness/reference build
  (`tools/build-harness.sh` -> `dist-harness/`) until corpus
  equivalence and the remaining retirement shape let it delete
  whole. Corpus checks now drive the raw artifact through
  runtime cvar-gated ledger taps in the composition.
- CI checks the architecture rules for Rust code: dependency direction, no
  globals or unsafe code outside the boundary, declared C/Rust crossings,
  approved and banned crates, host imports
  (`tools/check-rust-guardrails.py`). Wasm/JS size is reported, never
  gated; size discipline returns at Phase 9.
  `tools/check-review-triggers.py` flags symptoms of a 1:1 port for
  review.

Botlib flipped to Rust default-on 2026-12-25 and C botlib was
deleted from the product build 2026-12-26. Next is finishing E5:
corpus equivalence on the raw artifact, then binder and
harness/reference retirement. Emscripten remains only for
differential check C arms and the frozen reference until those
re-root or the corpus is re-recorded by operator decision. See
[docs/plan.md](docs/plan.md). Phased work with acceptance criteria and
the decisions behind it: [docs/fix-plan.md](docs/fix-plan.md), based on
[an architecture proposal](docs/architecture-proposal-claude-opus.md).

## Harness design

Q3 funnels everything through narrow streams — sysEvents, usercmds,
snapshots, trap calls — so the harness generalizes demos into an
**event ledger**: record events at boundaries on the reference
engine, replay into any implementation, compare observable
behavior. Equivalence is semantic, never structural checksums
(those would lock in legacy data models):

1. **VM execution: exact** — same trap calls, order, arguments.
2. **Simulation state: semantic with tolerance** — entities by
   stable ID, position/velocity/health/team/weapon/score/time;
   discrete exact, continuous within tolerance. Storage layout
   (ECS or anything else) is free.
3. **Rendering: perceptual** — screenshot diffs with tolerance.
4. **Protocol: semantic** — decoded snapshot state, not wire bytes.

Seeded playback pins determinism: `timedemo` + `fixedtime 50`
(frame stepping, virtualized clock), `harness_seed` (engine RNG
pinned and reseeded at playback start), `harness_ledger` (state
snapshot + screenshot every 30 frames, sound events tapped at the
cgame trap layer with resolved filenames). The demo is pluggable —
a name in the loaded pack or a path to a `.dm_68`/`.dm_71` file:

```bash
# Self-check: same build twice, diff ledgers + screenshots
.venv/bin/python harness/smoke.py --seeded-playback --seed 1337 --samples 20

# Record a golden ledger
.venv/bin/python harness/playback.py record --demo demo088-test1 \
    --seed 1337 --samples 20 --out harness/out/golden

# Compare two builds (e.g. main vs branch), same demo + seed
.venv/bin/python harness/playback.py compare --demo demo088-test1 \
    --seed 1337 --baseline-dist dist-main --candidate-dist dist \
    --out harness/out/compare

# Diff two recorded ledgers
python3 harness/ui_server.py   # visual: baseline vs candidate,
                               # step/auto-run, http://localhost:8940/
.venv/bin/python harness/playback.py compare-ledgers \
    harness/out/golden harness/out/compare/candidate
```

Full design, what is pinned, and remaining nondeterminism:
[docs/harness.md](docs/harness.md). Harness browser is
Firefox/llvmpipe (Chromium's SwiftShader segfaults on this engine;
Playwright is only the browser host, screenshots are in-engine) —
see [harness/README.md](harness/README.md).

![Demo playback, frame 600](docs/images/demo-playback.jpg)

## Quickstart

Prerequisites (Debian/Ubuntu/WSL):

```bash
sudo apt install git curl cmake build-essential xz-utils python3 python3-venv unzip xvfb libgl1-mesa-dri
```

```bash
./tools/setup.sh                     # emsdk 6.0.12 + Rust + venv + Firefox
source ~/.emsdk/emsdk_env.sh         # setup.sh installs emsdk there
./tools/build.sh                     # engine -> dist/ (ioquake3.wasm ~2.90MB)
./tools/fetch-assets.sh              # OpenArena 0.8.8 -> dist/baseoa/
python3 tools/make-harness-pack.py   # minimal ~45MB harness pack
python3 -m http.server -d dist 8000  # open http://localhost:8000/ and pick a game
# OpenArena: ioquake3.html?com_basegame=baseoa (after ./tools/fetch-assets.sh)
# Retail Quake III: copy your own baseq3/pak*.pk3 into dist/baseq3/, then
# ioquake3.html?com_basegame=baseq3. Retail files stay local, gitignored,
# never committed.
# After a failed CMake configure: rm -rf build, then rerun ./tools/build.sh
# (a poisoned cache keeps failing). Do not export CC=emcc globally: host
# tools need the host compiler; build.sh scopes emcc/em++ to the engine.
.venv/bin/python harness/smoke.py    # headless smoke test
./tools/sanity.py                    # cheap rules, ~10-60s; run before every commit
./tools/corpus.py list               # fixed corpus sessions S1-S8 (harness/corpus/)
./tools/corpus.py run S1             # one corpus session vs its locked golden
```

`tools/sanity.py` is the first tier: forbidden paths, asset guard, Rust
guardrails (incl. check negative-test docs), `cargo fmt`/`check`/
`clippy`/`test` (fmt and clippy only judge files you changed), Python
syntax, check specs. It lists every failure with a fix hint (`--quick`
skips cargo check/clippy/test). The eval loop's gate runs it first; a
failure is an admission rejection that never consumes an evaluation.
The scenario evaluations (corpus ledgers, checks) are the second tier.

This repo is developed standalone; the LAN portal that will consume
it pulls it in later through the JS embedding API.

## Layout

- `engine/` — ioquake3, squashed git subtree (our patches marked
  `idtech3-wasm:` so upstream merges stay clean)
- `rust/` — the Rust engine's crates and their design rules
- `binder/` — Rust static library linked into the engine
- `web/` — embedding page and JS API
- `harness/` — event ledger, seeded playback, equivalence checks
- `docs/` — plan, architecture, behavior tree, harness design
- `tools/` — build, asset fetch, harness pack, asset guard, `sanity.py`,
  `corpus.py` (run the fixed corpus sessions by hand)

Every developer tool (build, guards, harness, corpus, slice checks,
cbot trace/eval, perf, profile, eval loop) is indexed with exact
invocations and UI screenshots in [docs/tools/README.md](docs/tools/README.md);
the 93 slice checks are cataloged in
[docs/tools/checks.md](docs/tools/checks.md).

## Assets (never committed)

This repository is code only: no pk3s, zips, bundles, or large
files (small documentation screenshots under `docs/images/`,
≤256KB, are the one exception). A pre-commit hook plus CI enforce
it (`tools/check-no-assets.sh`):

```bash
git config core.hooksPath .githooks
```

Game data is fetched at build/serve time into gitignored `dist/`.
The full OpenArena set is ~366MB; the harness pack extracts only
QVMs, maps plus their shader/texture dependency closure, menu/gfx
basics, and the demo file (~28MB). For gameplay the direction is
lazy loading (IDBFS cache + fetch-on-demand per map/pack), not a
half-gig preload before boot. Demo files for goldens are likewise
sourced externally, never committed.

## Licensing

Engine is GPL (ioquake3 / id Tech 3). Game data is not in this
repo; OpenArena assets are free and fetched separately.
