# push-cube

A complete tiny game on the idtech3-wasm engine: one room, one
brush-model cube, walk into it to push it. Built as the worked example
for [tutorial 2](../../docs/tutorials/02-push-cube.md), which assumes
[tutorial 1, the trap interface](../../docs/tutorials/01-trap-interface.md).

## Build and run

```sh
./build.sh          # map + game/cgame QVMs -> build/pushcube/pak0.pk3,
                    # staged into ../../dist/pushcube/ if a dist exists
```

Then serve the engine dist (after `./tools/build.sh` and
`./tools/fetch-assets.sh` at the repo root) and open:

```
python3 -m http.server -d dist 8000
# open http://localhost:8000/ for the engine
```

It runs as a mod over OpenArena assets: the pushcube pk3 is a
game-directory overlay (`fs_game=pushcube` over the OpenArena
assets). The raw host takes no `fs_game` URL parameter, so there is
no direct link into the example. Assets are
fetched separately and never bundled. There is no ui module, so the
engine falls back to OpenArena's.

## Layout

- `map/make-map.py` — authors the map by driving caulk
  (`~/workspace/caulk`, `CAULK_MCP` env override) over MCP; writes
  `map/pushcube.caulk.json` (caulk's document) and `map/pushcube.map`
  (caulk's export). Re-run to regenerate; both outputs are committed.
- `tools/map2bsp.py` — minimal `.map` → IBSP v46 compiler (stdlib
  Python, axis-aligned box brushes only, one leaf, constant lightmaps).
  Sufficient for this map; not a q3map2 replacement.
- `code/game/pushcube_game.c` — the game module (guest hosted by the
  engine's server side): rules, entity spawning
  (`func_pushcube` via `trap_SetBrushModel`), authoritative movement
  from usercmds, push logic with relinking.
- `code/cgame/pushcube_cgame.c` — the cgame module (guest hosted by the
  engine's client side): presentation, snapshot
  interpolation, naive own-player prediction, scene building, HUD.
- `code/build-qvms.sh` — builds q3lcc/q3asm from `engine/code/tools`
  and compiles both modules to QVM bytecode.
- `build.sh` — all of the above, packaged as `pak0.pk3`.
- `build-rust.py`: same pk3 overlay with the game and cgame modules
  written in Rust (`guest/pushcube-game`, `guest/pushcube-cgame`,
  compiled to QVM through `tools/wasm2qvm` with the generated
  syscall tables). Packages all four Rust/C combinations
  (`rust-rust`, `c-rust`, `rust-c`, `c-c`) for comparison, and builds
  the `guest/pushcube-ui` scaffold to `ui.qvm` without packaging it.
- `build-sdk-assets.py`: packages the asset-only pk3 for the
  single-binary SDK app (`rust/apps/pushcube`), whose game, cgame,
  and UI modules are safe Rust crates linked into the binary
  (`rust/pushcube-game`, `rust/pushcube-cgame`, `rust/pushcube-ui`,
  shared movement in `rust/movement`). The pack carries the map BSP
  and no `vm/*.qvm` module code; composition fetches it through the
  asset overlay the app names. Composition does not drive registered
  native modules through the frame loop yet, so SDK parity is proven
  by direct module drive against recording hosts in the app crate's
  tests, not by an in-engine run.
- `verify-rust.py`: headless in-engine proof: scripted `+forward`
  under fixedtime, demo recorded and played back through the
  harness ledger; C baseline vs Rust variants final player/cube
  origins and byte-identical screenshots.

## Verified

Built and run headlessly in the prebuilt engine (Firefox/llvmpipe via
the harness): map loads, both QVMs load from the pk3, player spawns
grounded, scripted `+forward` walks into the cube and pushes it to the
east wall, stopping at the exact expected origin. Known simplifications
are listed in the tutorial and in code comments (naive prediction, no
step-up, cubes don't carry players).
