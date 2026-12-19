# AGENTS.md

Layout, build, and upstream-merge cheat sheet.

## Layout

- `engine/` — ioquake3 squashed subtree. Keep our changes small and
  marked `idtech3-wasm:` so subtree pulls merge cleanly. Anything that
  can live outside the engine goes in `web/` or `tools/`.
- `web/` — embedding page + JS API (the consumer contract).
- `harness/` — event ledger, replay, equivalence checks.
- `docs/` — plan.md, harness.md, architecture.md, behavior-tree.md.
  Read plan first; behavior-tree.md is the steering contract for
  the Rust rewrite (behavior-by-behavior, no 1:1 port).

## Build (Phase 0)

Pinned emsdk: 6.0.12 (matches upstream ioquake3 CI).

```bash
source ~/workspace/emsdk/emsdk_env.sh   # or your emsdk checkout
./tools/build.sh
python3 -m http.server -d dist 8000
# open http://localhost:8000/
```

## Upstream merges

```bash
git subtree pull --prefix engine ioq3 main --squash
```

## Rules

- No game data in the repo (pk3s are gitignored). OpenArena assets
  are fetched at build/serve time, not committed.
- Equivalence is semantic, not structural. See docs/harness.md.
- Every phase ends playable.
- Enable the asset guard hook once per clone:
  `git config core.hooksPath .githooks` (refuses pk3/zip/data/media
  and >1MB files outside `engine/`). CI runs the same check.
- Harness browser is Firefox/llvmpipe (Chromium SwiftShader segfaults; see harness/README.md). Harness uses the minimal pack (`tools/make-harness-pack.py`,
  ~26MB) by default, not the full OpenArena set.
