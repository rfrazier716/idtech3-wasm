# Renderer perf check

`tools/perf.py` runs the bundled demo under `timedemo 1` in a real
browser and reports fps and frame time (min/avg/max/stddev ms)
from the engine's own timedemo report. Timedemo renders identical
frames in every build, so product and C baseline do identical
work; wall time is the measurement.

## Full sequence from a fresh clone

Order matters: the pack needs the fetched assets, and the C
baseline links the pack, so build the pack before the baseline.

```sh
# 1. system packages (Debian/Ubuntu/WSL)
sudo apt install git curl cmake build-essential xz-utils python3 \
    python3-venv unzip xvfb libgl1-mesa-dri

# 2. toolchains + .venv + Playwright Firefox (idempotent)
./tools/setup.sh
#    if the browser fails to start for missing shared libraries:
sudo .venv/bin/python -m playwright install-deps firefox

# 3. assets, then the harness pack (perf.py refuses to run without
#    dist/baseoa/harness.pk3 and says so)
./tools/fetch-assets.sh
python3 tools/make-harness-pack.py

# 4. builds: product (Rust renderer), then C baseline
source ~/.emsdk/emsdk_env.sh
./tools/build.sh
./tools/build-c-renderer.sh

# 5. measure
.venv/bin/python tools/perf.py
```

Assets and the pack are never committed (`dist/` is gitignored).
If `harness/out/c-dist/baseoa/harness.pk3` is missing (baseline
built before the pack existed), `ln -sf "$PWD/dist/baseoa/harness.pk3"
harness/out/c-dist/baseoa/harness.pk3`.

## Method: interleaved randomized pairs

`perf.py` runs `--runs N` pairs (default 5). Each pair is one Rust
run and one C run in a random order (`--seed` fixes the shuffle;
the seed is printed). Interleaving makes thermal drift, boost
clocks and background load hit both builds alike, which sequential
"all Rust, then all C" blocks do not. The report gives per-system
medians plus the paired difference (rust - c) in fps and ms/frame
with a 95% confidence interval (Student t over the pair
differences) and the per-pair rust/c ratio. With fewer than 5
pairs the CI is wide and the tool says so; if the CI contains 1.0
there is no significant difference, do not read the point estimate.

Options: `--runs N`, `--width/--height`, `--browser chromium`,
`--no-baseline`, `--full` (full asset set instead of the harness
pack), `--software` (CI configuration, below).

## Windows / WSL2

Run inside WSL2. Headed Firefox needs WSLg (Windows 11 default)
or an X server; WSL2 GPU access goes through the Windows driver,
so the numbers reflect your actual GPU and driver, which is the
point. Without a display, `--headless` still uses the GPU path
in Firefox where available; `--software` forces CPU rasterization
(llvmpipe) and measures that instead, useful only for CI parity.

## Reference measurement (real machine)

Ryan's own PC (real GPU, headed Firefox, 800x600, default demo and
frames): Rust 51.4 fps, C baseline 55.4 fps, rust/c ratio 0.927
(Rust about 7% slower in frame rate). Reported as copy-pasted
medians from the earlier sequential-run version of the tool: no
CI, and exact hardware/driver were not recorded. Treat it as the
number to beat, and re-measure with `--runs 10` to get the paired
CI before comparing against it.

On the CI host (llvmpipe, `--software`, 200 frames, 2 pairs) Rust
is ~34 fps against ~50 fps for C: CPU rasterization with a very
different GL call mix (below), not a statement about real GPUs.

## Caveats

- Headless CI hosts have no GPU: `--software` numbers there are
  CPU-rasterizer throughput, a proxy for CPU-side renderer cost,
  not frame rate on real hardware.
- First run includes shader compile and texture upload; medians
  of three damp it. Use `--runs 5` for tighter numbers.
- Demo is `demo088-test1` from the harness pack; `--demo` takes
  another demo name in the loaded pack.

Default measurement is 1200 rendered frames (`--frames N`, 0 =
whole demo) timed between two in-engine screenshot markers after
a 60-frame warmup, so load and shader-compile time are excluded.

## Profiling: GPU counters

Two counter layers, same categories:

- In-engine (Rust only): `CountingGpu` wraps the `Gpu` trait in
  the product build and logs a `gpu-counters ...` summary line to
  the console every 600 frames (draws, indices, state changes,
  program switches, uniform sets, texture/buffer binds, buffer
  and texture uploads + bytes, VAO binds, clears, all per frame).
  Cost is integer increments per call; no flag needed.
- In-page (both builds): `tools/perf.py --counters` wraps
  WebGL2RenderingContext methods before load and reports the same
  categories per frame for product and C baseline. Whole-run
  totals divided by timedemo frames, so load-time uploads are
  included; compare builds, not absolutes. JS wrapping adds
  overhead: fps under --counters is not comparable to plain runs.

### Per-frame counters in SQLite

`--counters-db FILE` (implies `--counters`) appends every run and
every frame's counter deltas to a SQLite file, for both builds,
so counter differences can be queried per frame instead of read
from a whole-run average. A frame is one `requestAnimationFrame`
callback (the engine main loop is `emscripten_set_main_loop(fps=0)`,
i.e. rAF); a row holds the calls made since the previous callback.
Rows include load-time frames, so filter `frame` past the warmup.
The file accumulates across invocations; `session` separates them.

```sql
runs(run_id PK, session, pair, pos, label,   -- label: rust | c-baseline
     dist, demo, width, height, browser, software,
     frames, seconds, fps, avg_ms, min_ms, max_ms, stddev_ms)
frames(run_id -> runs, frame, t_ms,          -- t_ms = performance.now()
     draws, indices, state, program, uniforms, texbind, bufbind,
     bufup, bufbytes, texup, texbytes, vao, clears,
     PRIMARY KEY (run_id, frame))
```

```sh
sqlite3 -header -column perf.db "
  SELECT label, round(avg(draws),1) draws, round(avg(uniforms),1) uniforms,
         round(avg(state),1) state, round(avg(vao),1) vao
  FROM runs JOIN frames USING (run_id)
  WHERE frame > 150 GROUP BY label;"
-- worst frames by gap between callbacks (hitches), Rust:
sqlite3 perf.db "SELECT frame, t_ms - lag(t_ms) OVER (ORDER BY frame) dt
  FROM frames JOIN runs USING (run_id) WHERE label='rust' AND run_id=1
  ORDER BY dt DESC LIMIT 10;"
```

The wrapper adds JS cost to every GL call and rAF callback, so
fps from a counters run is not comparable to a plain run; use it
for call-mix comparisons. First finding: on the same frames Rust
makes ~4x the uniform calls (~1860 vs ~450) and ~300 VAO binds per
frame where C makes none, but ~4x fewer state calls (~200 vs ~815):
uniform upload volume is the first lead (short 200-frame run, so
re-check with the full default). `texbytes` sums the last argument of
`texImage2D` and is only meaningful for typed-array uploads.

## Profiling: Firefox profiler capture

`--firefox-profile DIR` starts the Gecko profiler at process
startup (`MOZ_PROFILER_STARTUP`, 1 ms interval, JS + native stacks,
threads GeckoMain/Compositor/Renderer/WebGL/DOM Worker) and writes
one `DIR/<session>-p<pair>-<label>.json` per run at browser
shutdown (`MOZ_PROFILER_SHUTDOWN`). Playwright's Firefox build
honours these; verified on this host (about 16 MB per 200-frame
run, ~12k samples per thread). Open a file at
https://profiler.firefox.com (From file); everything stays local.
Wasm frames are only named in a symbolized build (see "named Rust
stacks" below), otherwise they show as `wasm-function[N]`. The
profiler perturbs timing: use it for where, not for how fast.
Chromium has no equivalent flag here; use DevTools by hand.

## Profiling: phase marks

The renderer emits performance marks `idt3:begin-frame`,
`idt3:scene-submit`, `idt3:scene-done`, `idt3:end-frame` every
frame. They appear in Chrome DevTools Performance (Timings track)
and in Perfetto traces of Chrome; measure scene-submit to
scene-done for CPU scene cost, begin-frame to end-frame for the
whole renderer frame. Marks are cheap but not free; they are
always on in the product build.

## Profiling: named Rust stacks

Release Wasm strips names. For a profiling build with symbols:
build with debug info kept (`RUSTFLAGS="-C debuginfo=2"` for the
binder build and emcc `-g` / no wasm-opt strip; check
binder/build.sh flags), serve dist/, open Chrome DevTools >
Performance > record during timedemo. Wasm frames show Rust
function names; the hottest self-time functions are the CPU
hotspot list. Firefox: about:profiling, same idea, Wasm stacks
included. Pair with the counters: if GL call counts match C but
frame time does not, the gap is CPU work between calls
(allocation, sorting, tessellation); if call counts diverge,
batching/state caching is the lever. No optimization without
this evidence first.
