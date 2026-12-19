# Harness

Headless validation for the Wasm engine. Design: [docs/harness.md](../docs/harness.md).

## Running

```bash
./tools/setup.sh                 # emsdk + venv + headless Chromium
source ~/.emsdk/emsdk_env.sh
./tools/build.sh                 # engine -> dist/
./tools/fetch-assets.sh          # OpenArena 0.8.8 -> dist/baseoa (not committed)
python3 tools/make-harness-pack.py   # minimal ~23MB pack -> dist/baseoa/harness.pk3
.venv/bin/python harness/smoke.py            # menu boot + in-engine screenshot
.venv/bin/python harness/smoke.py --map aggressor
.venv/bin/python harness/smoke.py --timedemo
.venv/bin/python harness/smoke.py --full     # full 366MB asset set
```

## Why Playwright if screenshots are in-engine?

Playwright is the browser host, not the camera. Something has to run
the WebGL canvas, serve the page, inject console commands, and read
files back out of the Emscripten MEMFS. The screenshot itself is
taken by the engine (`screenshotJPEG`) because page screenshots of a
WebGL canvas without `preserveDrawingBuffer` come back black.

## Known blocker (2026-12-19, this VM)

Under headless-shell Chromium + SwiftShader the WebGL context is
lost ~1s after menu init, before the queued screenshot command
executes in the render backend; `glReadPixels` then returns garbage
dimensions and the engine dies on a huge hunk allocation. The
screenshot file never lands in MEMFS. Boot, QVM loading, and console
markers all pass; only rendering capture fails. Same failure with
the 23MB harness pack and the full 366MB set, so it is not asset
memory pressure. Next suspects: SwiftShader GPU-process crash on a
specific shader/texture, or headless-shell vs full Chromium (CI
installs full Playwright Chromium; watch the CI smoke result).
