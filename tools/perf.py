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
Runs are interleaved pairs (one Rust, one C, order shuffled per
pair) so drift in thermals/background load hits both equally; the
report gives per-system medians and the paired difference with a 95%
CI. Default 5 pairs. Browser is headed with real GPU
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
import random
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



COUNTER_KEYS = ["draws", "indices", "state", "program", "uniforms",
                "texbind", "bufbind", "bufup", "bufbytes", "texup",
                "texbytes", "vao", "clears"]

COUNTER_JS = """
window.__glCounters = {draws:0, indices:0, state:0, program:0, uniforms:0,
  texbind:0, bufbind:0, bufup:0, bufbytes:0, texup:0, texbytes:0,
  vao:0, clears:0, _prog:null};
(() => {
  const C = window.__glCounters;
  const P = WebGL2RenderingContext.prototype;
  const wrap = (name, fn) => { const orig = P[name];
    P[name] = function(...a) { fn(a); return orig.apply(this, a); }; };
  wrap('drawElements', a => { C.draws++; C.indices += a[1]; });
  wrap('drawArrays', a => { C.draws++; C.indices += a[2]; });
  wrap('useProgram', a => { if (a[0] !== C._prog) { C.program++; C._prog = a[0]; } });
  wrap('bindTexture', () => C.texbind++);
  wrap('bindBuffer', () => C.bufbind++);
  wrap('bindVertexArray', () => C.vao++);
  wrap('clear', () => C.clears++);
  const bytes = a => { const n = (a && a.byteLength) || (typeof a === 'number' ? a : 0); return n < 268435456 ? n : 0; };
  wrap('bufferData', a => { C.bufup++; C.bufbytes += bytes(a[1]); });
  wrap('bufferSubData', a => { C.bufup++; C.bufbytes += bytes(a[2]); });
  wrap('texImage2D', a => { C.texup++; C.texbytes += bytes(a[a.length-1]); });
  wrap('texSubImage2D', a => { C.texup++; C.texbytes += bytes(a[a.length-1]); });
  for (const n of ['enable','disable','depthMask','depthFunc','depthRange',
      'cullFace','blendFunc','blendFuncSeparate','polygonOffset','colorMask',
      'viewport','scissor','clearColor','clearDepth','texParameteri',
      'texParameterf','pixelStorei','enableVertexAttribArray',
      'disableVertexAttribArray','vertexAttribPointer','activeTexture'])
    wrap(n, () => C.state++);
  for (const n of Object.getOwnPropertyNames(P))
    if (n.startsWith('uniform')) wrap(n, () => C.uniforms++);
  // Per-frame samples: one row per requestAnimationFrame callback (the
  // engine's main loop is emscripten_set_main_loop(fps=0), i.e. rAF), as
  // the delta of every counter since the previous callback.
  const KEYS = ['draws','indices','state','program','uniforms','texbind',
    'bufbind','bufup','bufbytes','texup','texbytes','vao','clears'];
  const frames = window.__glFrames = [];
  let last = null;
  const raf = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = cb => raf(ts => {
    const row = [performance.now()];
    for (const k of KEYS) row.push(C[k] - (last ? last[k] : 0));
    frames.push(row);
    last = Object.assign({}, C);
    return cb(ts);
  });
})();
"""

def free_port() -> int:
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_once(dist: Path, args, tag: str = "run") -> dict:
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
                if args.firefox_profile:
                    # Gecko profiler, started at process startup and
                    # written at shutdown (see docs/perf.md).
                    kw["env"] = {
                        **kw.get("env", os.environ),
                        "MOZ_PROFILER_STARTUP": "1",
                        "MOZ_PROFILER_STARTUP_INTERVAL": "1",
                        "MOZ_PROFILER_STARTUP_FEATURES":
                            "js,stackwalk,cpu,threads",
                        "MOZ_PROFILER_STARTUP_FILTERS":
                            "GeckoMain,Compositor,Renderer,WebGL,DOM Worker",
                        "MOZ_PROFILER_SHUTDOWN": str(
                            Path(args.firefox_profile).resolve()
                            / f"{tag}.json")}
                    Path(args.firefox_profile).mkdir(parents=True,
                                                     exist_ok=True)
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
            if args.counters:
                page.add_init_script(COUNTER_JS)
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
            counters = frame_rows = None
            if args.counters:
                try:
                    counters = page.evaluate("window.__glCounters")
                    frame_rows = page.evaluate("window.__glFrames")
                except Exception:
                    pass
            browser.close()
        if not result and "perf-end" in stamps and "perf-start" in stamps:
            secs = stamps["perf-end"] - stamps["perf-start"]
            return {"counters": counters, "frame_rows": frame_rows, "frames": args.frames, "seconds": secs,
                    "fps": args.frames / secs, "min_ms": 0.0,
                    "avg_ms": secs * 1000 / args.frames,
                    "max_ms": 0.0, "stddev_ms": 0.0}
        if not result:
            tail = "\n".join(console[-15:])
            raise SystemExit(
                f"no timedemo report from {dist} within "
                f"{args.timeout}s; console tail:\n{tail}")
        g = result.groups()
        return {"counters": counters, "frame_rows": frame_rows, "frames": int(g[0]), "seconds": float(g[1]),
                "fps": float(g[2]), "min_ms": float(g[3]),
                "avg_ms": float(g[4]), "max_ms": float(g[5]),
                "stddev_ms": float(g[6])}
    finally:
        server.terminate()


SCHEMA = """
CREATE TABLE IF NOT EXISTS runs (
  run_id     INTEGER PRIMARY KEY,
  session    TEXT NOT NULL,     -- one perf.py invocation
  pair       INTEGER NOT NULL,  -- pair index within the session
  pos        INTEGER NOT NULL,  -- 0 = ran first in its pair, 1 = second
  label      TEXT NOT NULL,     -- 'rust' or 'c-baseline'
  dist       TEXT NOT NULL,
  demo       TEXT, width INTEGER, height INTEGER,
  browser    TEXT, software INTEGER,
  frames     INTEGER, seconds REAL, fps REAL,
  avg_ms     REAL, min_ms REAL, max_ms REAL, stddev_ms REAL
);
CREATE TABLE IF NOT EXISTS frames (
  run_id  INTEGER NOT NULL REFERENCES runs(run_id),
  frame   INTEGER NOT NULL,     -- rAF callback index since page load
  t_ms    REAL NOT NULL,        -- performance.now() at callback entry
  draws INTEGER, indices INTEGER, state INTEGER, program INTEGER,
  uniforms INTEGER, texbind INTEGER, bufbind INTEGER, bufup INTEGER,
  bufbytes INTEGER, texup INTEGER, texbytes INTEGER, vao INTEGER,
  clears INTEGER,               -- all: calls since the previous frame
  PRIMARY KEY (run_id, frame)
);
"""

# two-sided 95% Student t critical values, df 1..30
T95 = [12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262,
       2.228, 2.201, 2.179, 2.160, 2.145, 2.131, 2.120, 2.110, 2.101,
       2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052,
       2.048, 2.045, 2.042]


def paired_stats(diffs: list[float]):
    """mean, 95% CI half-width of a paired difference series."""
    n = len(diffs)
    m = statistics.fmean(diffs)
    if n < 2:
        return m, float("nan")
    se = statistics.stdev(diffs) / n ** 0.5
    t = T95[n - 2] if n - 1 <= 30 else 1.96
    return m, t * se


def preflight(dists: list[Path], args):
    """Fail before launching a browser if a pack is missing."""
    problems = []
    if not args.full:
        for d in dists:
            if not (d / "baseoa" / "harness.pk3").exists():
                problems.append(f"{d}/baseoa/harness.pk3 missing")
    for d in dists:
        if not (d / "ioquake3.html").exists():
            problems.append(f"{d}/ioquake3.html missing (build first)")
    if problems:
        raise SystemExit(
            "perf.py: cannot run:\n  " + "\n  ".join(problems) + "\n\n"
            "The harness pack is user-supplied, never committed. Create it:\n"
            "  ./tools/fetch-assets.sh          # OpenArena -> dist/baseoa/\n"
            "  python3 tools/make-harness-pack.py   # -> dist/baseoa/harness.pk3\n"
            "the C baseline links the pack from dist/; if harness/out/c-dist\n"
            "predates it: ln -sf $PWD/dist/baseoa/harness.pk3 "
            "harness/out/c-dist/baseoa/harness.pk3\n"
            "Full sequence: docs/perf.md. (--full skips the pack check.)")


def record(db, session, pair, pos, label, dist, args, r):
    cur = db.execute(
        "INSERT INTO runs (session,pair,pos,label,dist,demo,width,height,"
        "browser,software,frames,seconds,fps,avg_ms,min_ms,max_ms,"
        "stddev_ms) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        (session, pair, pos, label, str(dist), args.demo, args.width,
         args.height, args.browser, int(args.software), r["frames"],
         r["seconds"], r["fps"], r["avg_ms"], r["min_ms"], r["max_ms"],
         r["stddev_ms"]))
    rid = cur.lastrowid
    rows = r.get("frame_rows") or []
    db.executemany(
        f"INSERT INTO frames (run_id,frame,t_ms,{','.join(COUNTER_KEYS)}) "
        f"VALUES (?,?,?,{','.join('?' * len(COUNTER_KEYS))})",
        [(rid, i, row[0], *[int(v) for v in row[1:]])
         for i, row in enumerate(rows)])
    db.commit()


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
    ap.add_argument("--runs", type=int, default=5,
                    help="pairs (one Rust + one C run each, order "
                         "randomized per pair)")
    ap.add_argument("--seed", type=int, default=None,
                    help="seed for the per-pair order shuffle "
                         "(printed; default random)")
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
    ap.add_argument("--counters", action="store_true",
                    help="count WebGL calls in-page (both builds) and "
                         "report per-frame averages; adds JS overhead, "
                         "so fps with counters is not comparable")
    ap.add_argument("--counters-db", metavar="FILE",
                    help="also write every run and per-frame counter "
                         "deltas to this SQLite file (implies "
                         "--counters; schema in docs/perf.md)")
    ap.add_argument("--firefox-profile", metavar="DIR",
                    help="write a Gecko profile per run to DIR "
                         "(Firefox only; see docs/perf.md)")
    ap.add_argument("--full", action="store_true",
                    help="full asset set instead of harness pack")
    ap.add_argument("--timeout", type=int, default=600)
    args = ap.parse_args()
    if args.counters_db:
        args.counters = True
    if args.firefox_profile and args.browser != "firefox":
        raise SystemExit("--firefox-profile needs --browser firefox")

    prod = Path(args.dist)
    base = Path(args.baseline_dist)
    use_base = not args.no_baseline and (base / "ioquake3.html").exists()
    if not args.no_baseline and not use_base:
        msg = (f"baseline {base} not built; "
               "./tools/build-c-renderer.sh builds it")
        if args.require_baseline:
            raise SystemExit(msg)
        print(f"note: {msg}", file=sys.stderr)
    preflight([prod] + ([base] if use_base else []), args)
    try:
        import playwright  # noqa: F401
    except ImportError:
        raise SystemExit("playwright missing: run ./tools/setup.sh and use "
                         ".venv/bin/python (docs/perf.md)")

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

    import sqlite3
    db = None
    session = time.strftime("%Y%m%dT%H%M%S")
    if args.counters_db:
        db = sqlite3.connect(args.counters_db)
        db.executescript(SCHEMA)
    seed = args.seed if args.seed is not None else random.randrange(1 << 31)
    rng = random.Random(seed)
    systems = [("rust", prod)] + ([("c-baseline", base)] if use_base else [])
    pairs: list[dict[str, dict]] = []
    for i in range(args.runs):
        order = systems[:]
        rng.shuffle(order)
        got = {}
        for pos, (label, dist) in enumerate(order):
            r = run_once(dist, args, f"{session}-p{i}-{label}")
            got[label] = r
            if db:
                record(db, session, i, pos, label, dist, args, r)
            print(f"pair {i + 1}/{args.runs} [{pos + 1}/{len(order)}] "
                  f"{label}: {r['frames']} frames {r['seconds']:.1f}s "
                  f"{r['fps']:.1f} fps avg {r['avg_ms']:.2f} ms",
                  flush=True)
        pairs.append(got)

    print("\n--- perf results (copy-paste) ---")
    print(f"demo={args.demo} {args.width}x{args.height} "
          f"browser={args.browser} "
          f"{'software-gl' if args.software else 'gpu'} "
          f"pairs={args.runs} order-seed={seed} (interleaved, randomized)")
    for label, _ in systems:
        rs = [p[label] for p in pairs]
        fps = [r["fps"] for r in rs]
        ms = [r["avg_ms"] for r in rs]
        print(f"{label}: median {statistics.median(fps):.1f} fps "
              f"(mean {statistics.fmean(fps):.1f}, range "
              f"{min(fps):.1f}-{max(fps):.1f}), "
              f"{statistics.median(ms):.2f} ms avg, "
              f"{int(rs[0]['frames'])} frames")
        if rs[0].get("max_ms"):
            print(f"  frame time min/max {statistics.median(r['min_ms'] for r in rs):.0f}"
                  f"/{statistics.median(r['max_ms'] for r in rs):.0f} ms, "
                  f"stddev {statistics.median(r['stddev_ms'] for r in rs):.2f} ms")
    if args.counters:
        for label, _ in systems:
            c = pairs[0][label].get("counters")
            if c:
                f = max(1, pairs[0][label]["frames"])
                print(f"{label} gl/frame: "
                      + " ".join(f"{k}={c[k] / f:.1f}" for k in COUNTER_KEYS)
                      + " (whole run incl. load)")
    if len(systems) == 2:
        d_fps = [p["rust"]["fps"] - p["c-baseline"]["fps"] for p in pairs]
        d_ms = [p["rust"]["avg_ms"] - p["c-baseline"]["avg_ms"]
                for p in pairs]
        ratios = [p["rust"]["fps"] / p["c-baseline"]["fps"] for p in pairs]
        m, h = paired_stats(d_fps)
        print(f"paired diff rust-c: {m:+.2f} fps +/- {h:.2f} (95% CI), "
              f"{statistics.fmean(d_ms):+.2f} ms/frame +/- "
              f"{paired_stats(d_ms)[1]:.2f}")
        rm, rh = paired_stats(ratios)
        print(f"paired rust/c fps ratio: median "
              f"{statistics.median(ratios):.3f}, mean {rm:.3f} +/- {rh:.3f}"
              f" (95% CI), per pair "
              + " ".join(f"{x:.3f}" for x in ratios))
        if args.runs < 5:
            print("note: fewer than 5 pairs; the CI is wide, use --runs 5+")
        elif rm - rh <= 1.0 <= rm + rh:
            print("verdict: CI includes 1.0, no significant difference")
    if db:
        print(f"counters db: {args.counters_db} (session {session})")
    print("--- end perf results ---")
    return 0


if __name__ == "__main__":
    sys.exit(main())
