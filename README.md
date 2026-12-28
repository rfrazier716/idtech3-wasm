# idtech3-wasm

**Building a Rust-compatible QVM engine**: a Rust rewrite of the
id Tech 3 engine (starting from [ioquake3](https://ioquake3.org/))
that respects the QVM ABI, so existing QVM game modules (game /
cgame / ui) and pk3 content packs run unmodified on the new engine.
Backwards-compatible core, opt-in extensions (higher entity caps,
swappable physics, extra syscalls via capability negotiation) for
new content packs. One engine build, many shooters.

**The product is a self-contained Wasm module with zero external
dependencies.** `tools/build.sh` builds `dist/host_web.wasm`, a raw
`wasm32-unknown-unknown` Rust module, plus the hand-written JS shell
in `web/host.js`: no Emscripten runtime, no SDL, no binder code in
the artifact. The shell supplies canvas, input, audio, storage, and
a datagram transport callback. The product carries no test
instrumentation: `web/raw.html` takes no URL parameters and exposes
no globals, and the harness (ledger, transcripts, virtual clock,
network schedule, fault injection) exists only in the debug build,
`tools/build.sh --debug` into `dist-debug/`, which the harness and
the gate run against. Never deploy `dist-debug/`. Assets are never bundled: they are
user-supplied or fetched separately (OpenArena's free assets are the
default pack), cached in OPFS, and loaded on demand rather than
preloaded.

The rewrite is behavior by behavior, not a function-by-function
port: the C engine is the spec, and each Rust subsystem must prove
semantic equivalence against it in the validation harness before it
replaces the original. Steering rules are in
[AGENTS.md](AGENTS.md); subsystem contracts are in
[docs/architecture.md](docs/architecture.md).

![Seeded demo playback, in-engine screenshot from the harness](docs/images/seeded-playback.jpg)

*OpenArena demo playback in the Wasm engine, captured in-engine by
the seeded-playback harness (frame 300 of demo088-test1).*

## What runs today

The QVM runtime, snapshot codec and channel, pk3 filesystem,
collision, sound mixing, material parsing and compilation, the
renderer, the server host, the client host and transport, and
botlib are Rust. The C client, server, renderer, and botlib are out
of the product build; their source stays in `engine/` as reference
for the harness and differential checks, not built into the
product, and no C is linked into the shipped artifact at all:
the product guardrail proves every linked object is a Rust
codegen unit. The binder and the Emscripten harness build are
deleted; Emscripten remains only for the differential checks'
C reference arms and for building the frozen all-C reference
from history. See [docs/architecture.md](docs/architecture.md).

Equivalence is checked, not asserted: seeded deterministic playback
(two runs of the bundled demo, seed 1337, byte-identical ledgers and
screenshots), live bot matches, CTF and server-lifecycle matches
against locked goldens, network-schedule impairment, 56 renderer
scenes compared with the C renderer, and per-behavior slice checks
in `harness/checks/`. Which behaviors are checked by what, and
which are still `UNKNOWN`, is listed in
[docs/coverage.md](docs/coverage.md). `UNKNOWN` means unchecked,
not dead code.

![OpenArena menu drawn by the Rust renderer](docs/images/rust-renderer-menu.jpg)
![Live play on aggressor drawn by the Rust renderer](docs/images/rust-renderer-aggressor.jpg)

*Menu and live play on `aggressor`, drawn by the Rust renderer,
in-engine screenshots from the smoke harness.*

![Bot match, C server left and Rust server right](docs/images/compare-server-bot-match.jpg)
![status console, C server left and Rust server right](docs/images/compare-server-status.jpg)

*Left: C server baseline. Right: Rust server. Same harness pack,
seed 1337, `aggressor`, after 1200 fixed-time frames; the bot-match
frames are byte-identical. Menu and map comparisons:
`docs/images/compare-server-menu.jpg`,
`docs/images/compare-server-aggressor.jpg`.*

![OpenArena menu on the Rust client](docs/images/rust-client-menu.jpg)
![Live play on aggressor on the Rust client](docs/images/rust-client-map.jpg)

*Menu and live play on `aggressor`, Rust client and Rust renderer,
in-engine screenshots from the smoke harness.*

CI checks the architecture rules for Rust code: dependency
direction, no globals or unsafe code outside the boundary, declared
C/Rust crossings, approved and banned crates, host imports
(`tools/check-rust-guardrails.py`). Wasm/JS size is reported, never
gated. `tools/check-review-triggers.py` flags symptoms of a 1:1
port for review.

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
   is free.
3. **Rendering: perceptual** — screenshot diffs with tolerance.
4. **Protocol: semantic** — decoded snapshot state, not wire bytes.

Seeded playback pins determinism: `timedemo` + `fixedtime 50`
(frame stepping, virtualized clock), `harness_seed` (engine RNG
pinned and reseeded at playback start), `harness_ledger` (state
snapshot + screenshot every 30 frames; sound events tapped at the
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

Full design and what is pinned: [docs/harness.md](docs/harness.md).
The harness browser is Firefox/llvmpipe (Chromium's SwiftShader
segfaults on this engine; Playwright is only the browser host,
screenshots are in-engine) — see
[harness/README.md](harness/README.md).

![Demo playback, frame 600](docs/images/demo-playback.jpg)

## Quickstart

Prerequisites (Debian/Ubuntu/WSL):

```bash
sudo apt install git curl cmake build-essential xz-utils python3 python3-venv unzip xvfb libgl1-mesa-dri
```

```bash
./tools/setup.sh                     # emsdk + Rust + venv + Firefox
./tools/build.sh                     # raw product -> dist/host_web.wasm + shell
./tools/build.sh --debug             # debug build (harness hooks) -> dist-debug/
./tools/fetch-assets.sh              # OpenArena 0.8.8 -> dist/baseoa/
python3 tools/make-harness-pack.py   # minimal harness pack
python3 -m http.server -d dist 8000  # open http://localhost:8000/ and pick a game
# Retail Quake III: copy your own baseq3/pak*.pk3 into dist/baseq3/
# first. Retail files stay local, gitignored, never committed.
.venv/bin/python harness/smoke.py    # headless smoke test
./tools/sanity.py                    # cheap rules; run before every commit
./tools/corpus.py list               # fixed corpus sessions (harness/corpus/)
./tools/corpus.py run S1             # one corpus session vs its locked golden
```

The product build needs no Emscripten. emsdk (installed by
`tools/setup.sh`) is only for the differential checks that compile
C reference arms with emcc, and for building the frozen all-C
reference from history. Never export `CC=emcc` globally: host
tools need the host compiler.

`tools/sanity.py` is the first tier: forbidden paths, asset guard,
doc images referenced from a kept doc, generated docs fresh
(check catalog, tutorial reader), Rust guardrails (incl. check
negative-test docs), `cargo fmt`/
`check`/`clippy`/`test` (fmt and clippy only judge files you
changed), Python syntax, check specs. It lists every failure with a
fix hint (`--quick` skips cargo check/clippy/test). The scenario
evaluations (corpus ledgers, checks) are the second tier.

## Layout

- `engine/` — ioquake3, squashed git subtree (our patches marked
  `idtech3-wasm:` so upstream merges stay clean); retained C source
  is reference for the harness, not product code
- `rust/` — the Rust engine's crates and their design rules
- `web/` — embedding page and JS shell (the consumer contract)
- `guest/` — Rust guest modules and the QVM authoring libraries
- `examples/` — example games and guests
- `harness/` — event ledger, seeded playback, equivalence checks
- `docs/` — architecture, harness design, coverage, perf, tutorials
- `tools/` — build, asset fetch, harness pack, asset guard,
  `sanity.py`, `corpus.py`
- `loop/` — gate and corpus machinery

Every developer tool is indexed with exact invocations in
[docs/tools/README.md](docs/tools/README.md); the slice checks are
cataloged in [docs/tools/checks.md](docs/tools/checks.md).

## Assets (never committed)

This repository is code only: no pk3s, zips, bundles, or large
files (small documentation screenshots under `docs/images/`,
≤256KB, are the one exception). A pre-commit hook plus CI enforce
it (`tools/check-no-assets.sh`):

```bash
git config core.hooksPath .githooks
```

Game data is fetched at build/serve time into gitignored `dist/`
and cached in the browser in OPFS. The full OpenArena set is
~366MB; the harness pack extracts only QVMs, maps plus their
shader/texture dependency closure, menu/gfx basics, and the demo
file. Demo files for goldens are likewise sourced externally,
never committed.

## Licensing

Engine is GPL (ioquake3 / id Tech 3). Game data is not in this
repo; OpenArena assets are free and fetched separately.
