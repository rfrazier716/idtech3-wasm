# Renderer perf check

`tools/perf.py` runs the bundled demo under `timedemo 1` in a real
browser and reports fps and frame time (min/avg/max/stddev ms)
from the engine's own timedemo report. Timedemo renders identical
frames in every build, so product and C baseline do identical
work; wall time is the measurement.

## One command (your PC)

After one-time setup (`./tools/setup.sh`) and builds:

```sh
source ~/.emsdk/emsdk_env.sh && ./tools/build.sh
./tools/build-c-renderer.sh
.venv/bin/python tools/perf.py
```

That runs product (`dist/`, Rust renderer) and C baseline
(`harness/out/c-dist/`) three times each at 800x600, headed with
real GPU, and prints a copy-paste results block with medians and
the rust/c fps ratio. Options: `--runs N`, `--width/--height`,
`--browser chromium`, `--no-baseline`, `--full` (full asset set
instead of the harness pack).

## Windows / WSL2

Run inside WSL2. Headed Firefox needs WSLg (Windows 11 default)
or an X server; WSL2 GPU access goes through the Windows driver,
so the numbers reflect your actual GPU and driver, which is the
point. Without a display, `--headless` still uses the GPU path
in Firefox where available; `--software` forces CPU rasterization
(llvmpipe) and measures that instead, useful only for CI parity.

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
