#!/usr/bin/env python3
"""Renderer perf check: timedemo fps / frame time, product vs C baseline.

Runs the bundled demo (demo088-test1) under `timedemo 1` in a real
browser via Playwright and parses the engine's own report line
("N frames S seconds F fps min/avg/max/stddev ms", CL_DemoCompleted).
Timedemo advances demo time 50ms per rendered frame regardless of
wall clock, so frames are identical work in every build; wall time
is the measurement. No fixedtime, no harness ledger: those pin
determinism for checks and would distort timing.

Defaults: product dist/ and, if present, the C-renderer baseline
harness/out/c-dist (build it with ./tools/build-c-renderer.sh).
Three runs each, median reported. Browser is headed with real GPU
by default so a desktop run measures the actual graphics stack;
--software forces the CI configuration (Firefox + llvmpipe) used
on headless hosts, which measures CPU rasterization, not a GPU.

Usage (repo root, after ./tools/setup.sh and a build):
  .venv/bin/python tools/perf.py
  .venv/bin/python tools/perf.py --runs 5 --width 1920 --height 1080
  .venv/bin/python tools/perf.py --dist dist --baseline-dist harness/out/c-dist
Windows: run inside WSL2 (headed browser needs WSLg or an X server),
or pass --headless; note WSL2 GPU access goes through the Windows
driver, which is the point of measuring on your own PC.
"""
import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FPS_RE = re.compile(
    r"(\d+) frames ([\d.]+) seconds ([\d.]+) fps "
    r"([\d.]+)/([\d.]+)/([\d.]+)/([\d.]+) ms")


def free_port() -> int:
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_once(dist: Path, args) -> dict:
    from playwright.sync_api import sync_playwright

    cmds = ["+set r_mode -1", f"+set r_customwidth {args.width}",
            f"+set r_customheight {args.height}",
            "+set r_postProcess 0", "+set r_hdr 0",
            "+set r_normalMapping 0", "+set r_specularMapping 0",
            "+set r_deluxeMapping 0", "+set r_shadows 0",
            "+set r_picmip 2", "+set timedemo 1",
            f"+demo {args.demo}"]
    if args.frames:
        cmds += ["+wait 60", "+screenshotJPEG perf-start",
                 f"+wait {args.frames}", "+screenshotJPEG perf-end"]
    url_args = "%20".join(
        c.replace("+", "%2b").replace(" ", "%20") for c in cmds)
    harness_config = json.dumps(
        {"baseoa": {"files": [{"src": "baseoa/harness.pk3",
                               "dst": "/baseoa"}]}})
    port = free_port()
    server = subprocess.Popen(
        [sys.executable, "-m", "http.server", str(port), "-d", str(dist)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(1)
        console: list[str] = []
        stamps: dict[str, float] = {}
        with sync_playwright() as p:
            if args.browser == "firefox":
                kw = {"headless": args.headless}
                if args.software:
                    kw["env"] = {**os.environ,
                                 "LIBGL_ALWAYS_SOFTWARE": "1"}
                    kw["firefox_user_prefs"] = {
                        "webgl.force-enabled": True,
                        "webgl.disabled": False,
                        "gfx.webrender.software": True,
                        "layers.acceleration.disabled": True}
                browser = p.firefox.launch(**kw)
            else:
                browser = p.chromium.launch(
                    headless=args.headless,
                    executable_path=os.environ.get(
                        "CHROME_HEADLESS_SHELL"),
                    args=["--no-sandbox",
                          "--autoplay-policy=no-user-gesture-required"])
            page = browser.new_page(
                viewport={"width": args.width, "height": args.height})
            def on_console(m):
                console.append(m.text)
                for tag in ("perf-start", "perf-end"):
                    if f"screenshots/{tag}.jpg" in m.text:
                        stamps[tag] = time.time()
            page.on("console", on_console)
            page.on("pageerror",
                    lambda e: console.append(f"PAGEERROR: {e}"))

            def route(r):
                url = r.request.url
                if url.endswith("ioquake3-config.json") and not args.full:
                    r.fulfill(content_type="application/json",
                              body=harness_config)
                else:
                    r.continue_()
            page.route("**/*", route)
            page.goto(f"http://localhost:{port}/ioquake3.html"
                      f"?com_basegame=baseoa&args={url_args}")
            deadline = time.time() + args.timeout
            result = None
            while time.time() < deadline:
                page.wait_for_timeout(100)
                for line in console:
                    m = FPS_RE.search(line)
                    if m:
                        result = m
                        break
                if "perf-end" in stamps:
                    break
                if result or any("ERROR:" in l or "CONTEXT_LOST" in l
                                 for l in console):
                    break
            browser.close()
        if not result and "perf-end" in stamps and "perf-start" in stamps:
            secs = stamps["perf-end"] - stamps["perf-start"]
            return {"frames": args.frames, "seconds": secs,
                    "fps": args.frames / secs, "min_ms": 0.0,
                    "avg_ms": secs * 1000 / args.frames,
                    "max_ms": 0.0, "stddev_ms": 0.0}
        if not result:
            tail = "\n".join(console[-15:])
            raise SystemExit(
                f"no timedemo report from {dist} within "
                f"{args.timeout}s; console tail:\n{tail}")
        g = result.groups()
        return {"frames": int(g[0]), "seconds": float(g[1]),
                "fps": float(g[2]), "min_ms": float(g[3]),
                "avg_ms": float(g[4]), "max_ms": float(g[5]),
                "stddev_ms": float(g[6])}
    finally:
        server.terminate()


def bench(label: str, dist: Path, args) -> dict:
    if not (dist / "ioquake3.html").exists():
        raise SystemExit(f"{label}: {dist}/ioquake3.html missing; "
                         "build first (see docs/perf.md)")
    runs = []
    for i in range(args.runs):
        r = run_once(dist, args)
        runs.append(r)
        print(f"{label} run {i + 1}/{args.runs}: {r['frames']} frames "
              f"{r['seconds']:.1f}s {r['fps']:.1f} fps "
              f"avg {r['avg_ms']:.2f} ms", flush=True)
    med = {k: statistics.median(r[k] for r in runs)
           for k in runs[0]}
    med["label"] = label
    med["runs"] = runs
    return med


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", default=str(ROOT / "dist"),
                    help="product build (default dist/)")
    ap.add_argument("--baseline-dist",
                    default=str(ROOT / "harness/out/c-dist"),
                    help="C-renderer baseline build; skipped if absent "
                         "unless --require-baseline")
    ap.add_argument("--require-baseline", action="store_true")
    ap.add_argument("--no-baseline", action="store_true")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--width", type=int, default=800)
    ap.add_argument("--height", type=int, default=600)
    ap.add_argument("--demo", default="demo088-test1")
    ap.add_argument("--frames", type=int, default=1200,
                    help="rendered frames before disconnect "
                         "(0 = whole demo)")
    ap.add_argument("--browser", choices=["firefox", "chromium"],
                    default="firefox")
    ap.add_argument("--headless", action="store_true")
    ap.add_argument("--software", action="store_true",
                    help="force software GL (CI/headless hosts)")
    ap.add_argument("--full", action="store_true",
                    help="full asset set instead of harness pack")
    ap.add_argument("--timeout", type=int, default=600)
    args = ap.parse_args()
    if args.software:
        # llvmpipe WebGL needs a display (see harness/smoke.py):
        # headed under xvfb, like the checks.
        args.headless = False
        if (args.browser == "firefox"
                and not os.environ.get("DISPLAY")
                and not os.environ.get("PERF_XVFB")
                and shutil.which("xvfb-run")):
            os.environ["PERF_XVFB"] = "1"
            os.execvp("xvfb-run",
                      ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
                       sys.executable, str(Path(__file__).resolve()),
                       *sys.argv[1:]])

    results = [bench("rust", Path(args.dist), args)]
    base = Path(args.baseline_dist)
    if not args.no_baseline and (base / "ioquake3.html").exists():
        results.append(bench("c-baseline", base, args))
    elif not args.no_baseline:
        msg = (f"baseline {base} not built; "
               "./tools/build-c-renderer.sh builds it")
        if args.require_baseline:
            raise SystemExit(msg)
        print(f"note: {msg}", file=sys.stderr)

    print("\n--- perf results (copy-paste) ---")
    print(f"demo={args.demo} {args.width}x{args.height} "
          f"browser={args.browser} "
          f"{'software-gl' if args.software else 'gpu'} "
          f"runs={args.runs} median")
    for r in results:
        extra = (f", {r['min_ms']:.0f}/{r['max_ms']:.0f} min/max ms, "
                 f"stddev {r['stddev_ms']:.2f} ms"
                 if r["max_ms"] else "")
        print(f"{r['label']}: {r['fps']:.1f} fps, "
              f"{r['avg_ms']:.2f} ms avg{extra}, "
              f"{int(r['frames'])} frames {r['seconds']:.1f}s")
    if len(results) == 2:
        ratio = results[0]["fps"] / results[1]["fps"]
        print(f"rust/c fps ratio: {ratio:.3f}")
    print("--- end perf results ---")
    return 0


if __name__ == "__main__":
    sys.exit(main())
