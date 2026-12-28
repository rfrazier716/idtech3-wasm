# Harness

Headless validation for the Wasm engine. Design: [docs/harness.md](../docs/harness.md).
All developer tools, including this harness, are indexed in
[docs/tools/README.md](../docs/tools/README.md); slice checks are
cataloged in [docs/tools/checks.md](../docs/tools/checks.md).

## Running

```bash
./tools/setup.sh                 # emsdk + venv + Firefox
source ~/.emsdk/emsdk_env.sh
./tools/build.sh --debug         # debug build (harness feature) -> dist-debug/
./tools/fetch-assets.sh          # OpenArena 0.8.8 -> dist/baseoa (not committed)
python3 tools/make-harness-pack.py   # minimal ~26MB pack -> dist/baseoa/harness.pk3
.venv/bin/python harness/smoke.py            # menu boot + in-engine screenshot
.venv/bin/python harness/smoke.py --map aggressor --wait-frames 1200
.venv/bin/python harness/smoke.py --timedemo --wait-frames 600
.venv/bin/python harness/smoke.py --full     # full 366MB asset set
```

System deps for the default browser: `xvfb` and Mesa llvmpipe
(`libgl1-mesa-dri` on Debian/Ubuntu). With no `DISPLAY`, smoke.py
re-execs itself under `xvfb-run`.

## Why Playwright if screenshots are in-engine?

Playwright is the browser host, not the camera. Something has to run
the WebGL canvas, serve the page, inject console commands, and read
files back out of the Emscripten MEMFS. The screenshot itself is
taken by the engine (`screenshotJPEG`) because page screenshots of a
WebGL canvas without `preserveDrawingBuffer` come back black.

## Browser choice: Firefox/llvmpipe, not Chromium/SwiftShader

Resolved 2026-12-19. Under Chromium the WebGL context was lost
~0.5s after menu init, before any queued screenshot or map load
completed, with both the harness pack and the full asset set.

Root cause: the GPU process segfaults inside SwiftShader's Vulkan
driver (`libvk_swiftshader.so`, null deref at +0x2cc139 in Chrome
161; confirmed via `--in-process-gpu` stack trace and crashpad
minidump). Reproduced in headless-shell and full Chrome, versions
138/141/161, headed under Xvfb, at 320x240 and 800x600, with every
ANGLE backend flag (`swiftshader`, `swiftshader-webgl`, `gl-egl`,
`vulkan`, `null`, `--disable-gpu`) — all fall back to SwiftShader
Vulkan in this environment — and with GPU watchdog disabled/raised.
It is not a specific draw: no-oping drawElements/buffer uploads/
texture uploads/shader compiles from JS still loses the context,
and identical menu frames render fine for ~1s before the crash.
A minimal WebGL2 page and a 115-program/90-texture stress page run
indefinitely, so it is some interaction between this engine's GL
usage pattern and SwiftShader, not generic WebGL breakage.

Firefox with Mesa llvmpipe (`LIBGL_ALWAYS_SOFTWARE=1`, headed under
Xvfb; headless Firefox cannot create a WebGL context here) renders
correctly, including the second `R_Init` on map/demo load.
`--browser chromium` keeps the old path for comparison/regression
checks if SwiftShader ever gets fixed.

## Screenshot timing fix

The first working Firefox run produced a pure-black in-engine
screenshot: console-queued `RC_SCREENSHOT` executed before the
frame's draws, reading the WebGL drawing buffer after compositing
had cleared it. `RB_ExecuteRenderCommands` now defers screenshot
commands to just before `RC_SWAP_BUFFERS` (marked `idtech3-wasm:`
in `engine/code/renderergl2/tr_backend.c`).

Verified 2026-12-19 (harness pack 25.6MB, includes aggressor +
oa_shouse, the demo088-test1 map): menu screenshot 62KB, 4.0%
non-black (menu is mostly black); `--map aggressor` 94KB, 82%
non-black; `--timedemo` 113KB, 75% non-black. All pass.

## Seeded deterministic playback

```bash
# Self-check: same dist twice, diff ledgers + screenshots
.venv/bin/python harness/smoke.py --seeded-playback --seed 1337 --samples 20

# Record a golden (demo name in pack, or path to .dm_68/.dm_71 file)
.venv/bin/python harness/playback.py record --demo demo088-test1 \
    --seed 1337 --samples 20 --out harness/out/golden
.venv/bin/python harness/playback.py record --demo ~/demos/match.dm_71 \
    --seed 42 --full --out harness/out/match-golden

# Compare two builds (e.g. main vs branch dist), same demo+seed
.venv/bin/python harness/playback.py compare --demo demo088-test1 \
    --seed 1337 --baseline-dist dist-main --candidate-dist dist \
    --out harness/out/compare

# Diff two recorded ledgers (dirs or .jsonl files)
python3 harness/ui_server.py   # visual: baseline vs candidate,
                               # step/auto-run, http://localhost:8940/
.venv/bin/python harness/playback.py compare-ledgers \
    harness/out/golden harness/out/compare/candidate
```

Exit 0 = equivalent within tolerance, 1 = divergence. External demo
files are injected into MEMFS at `baseoa/demos/`; their map/assets
must be in the loaded pack (`--full` for the complete OA set).
Demos are never committed. See docs/harness.md for what is pinned.
