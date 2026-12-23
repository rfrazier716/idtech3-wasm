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
