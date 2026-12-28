#!/usr/bin/env python3
"""E2E gameplay capture of the target range: the five #125 beats.

Not a gate and not a check: a recording for the PR. It drives the
product raw page (the range app build) in Firefox through
Playwright, the harness's existing browser stack
(harness/raw-page-smoke.py), and records with Playwright's own
video recorder (`record_video_dir`; Playwright ships its ffmpeg,
no new dependency). Console commands go in through
`window.__rawHost.exec`, the raw page's command queue.

Beats (game-side positions in rust/range-game/src/lib.rs BEATS;
`range_beat N` teleports the player there and sets the weapon):

  1. lean headshot around the corner   (rifle, fire)
  2. miss through the empty hull corner (rifle, fire)
  3. rail pierces two dummies           (rail, fire)
  4. crate hit                          (rifle, fire)
  5. blocked by hull and crate, not by boxes (walk)

Prerequisites (host):

  IDT3_SDK_APP=range ./tools/build-host-web.sh      # dist-host/
  python3 examples/target-range/build-assets.py     # range/pak0.pk3
  OpenArena packs in dist/baseoa (./tools/fetch-assets.sh)

Usage:

  .venv/bin/python examples/target-range/capture.py \\
      [--dist-host dist-host] [--baseoa dist/baseoa] [--out harness/out/range-capture]

Writes <out>/video/*.webm, <out>/frames/beat-N-{before,after}.png,
<out>/console.log. Convert for the PR if wanted:
  ffmpeg -i <out>/video/*.webm -c:v libx264 -pix_fmt yuv420p range.mp4
(Playwright's bundled ffmpeg is VP8-only; use a system ffmpeg.)
"""
import argparse
import functools
import http.server
import os
import socket
import sys
import threading
import time
import urllib.parse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
BEATS = 5
WALK_BEAT = 5
SLIDE_FRAMES = 5


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def stage(serve: Path, dist_host: Path, baseoa: Path, pack: Path):
    """Serve dir: the raw page and wasm, baseoa packs, range overlay."""
    (serve / "baseoa").mkdir(parents=True, exist_ok=True)
    (serve / "range").mkdir(parents=True, exist_ok=True)
    links = [(serve / n, dist_host / n) for n in ("raw.html", "host.js", "host_web.wasm")]
    links += [(serve / "baseoa" / p.name, p) for p in sorted(baseoa.glob("*.pk3"))]
    links.append((serve / "range" / "pak0.pk3", pack))
    for link, target in links:
        if not target.exists():
            sys.exit(f"missing {target}")
        link.unlink(missing_ok=True)
        link.symlink_to(target.resolve())


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dist-host", type=Path, default=ROOT / "dist-host")
    ap.add_argument("--baseoa", type=Path, default=ROOT / "dist" / "baseoa")
    ap.add_argument("--pack", type=Path, default=HERE / "build" / "range" / "pak0.pk3")
    ap.add_argument("--out", type=Path, default=ROOT / "harness" / "out" / "range-capture")
    ap.add_argument("--size", default="1280x720")
    ap.add_argument("--boot-timeout", type=int, default=180)
    ap.add_argument("--beats", default="1,2,3,4,5", help="which beats, comma-separated")
    ap.add_argument("--settle", type=float, default=2.0, help="seconds after each teleport")
    ap.add_argument("--route-only", action="store_true",
                    help="boot, look, walk forward, record: proves the capture route "
                         "without the beats (which need the S3 fill)")
    args = ap.parse_args()
    if not os.environ.get("DISPLAY"):
        w, h = args.size.split("x")
        os.execvp("xvfb-run", ["xvfb-run", "-a", "-s", f"-screen 0 {w}x{h}x24",
                               sys.executable, __file__, *sys.argv[1:]])
    from playwright.sync_api import sync_playwright  # harness dependency

    width, height = (int(v) for v in args.size.split("x"))
    serve = args.out / "serve"
    frames = args.out / "frames"
    frames.mkdir(parents=True, exist_ok=True)
    stage(serve, args.dist_host, args.baseoa, args.pack)
    port = free_port()
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(serve))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    console = []
    with sync_playwright() as p:
        browser = p.firefox.launch(
            headless=False,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={"webgl.force-enabled": True, "webgl.disabled": False,
                                "gfx.webrender.software": True,
                                "layers.acceleration.disabled": True})
        context = browser.new_context(
            viewport={"width": width, "height": height},
            record_video_dir=str(args.out / "video"),
            record_video_size={"width": width, "height": height})
        page = context.new_page()
        page.on("console", lambda m: console.append(m.text))
        page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))
        boot = "set sv_fps 20; map range"
        page.goto(f"http://127.0.0.1:{port}/raw.html?exec=" + urllib.parse.quote(boot))

        def logs():
            return page.evaluate("() => window.__rawHost?.logs ?? []")

        def run(line):
            page.evaluate("(line) => window.__rawHost.exec(line)", line)

        def wait_frames(n):
            start = page.evaluate("() => window.__rawHost.frames()")
            while page.evaluate("() => window.__rawHost.frames()") - start < n:
                time.sleep(0.005)

        deadline = time.time() + args.boot_timeout
        while time.time() < deadline and not any("range cgame: initialized" in l for l in logs()):
            time.sleep(1)
        if not any("range cgame: initialized" in l for l in logs()):
            print("range did not start; last logs:", *logs()[-20:], sep="\n  ")
            return 1
        time.sleep(3)

        beats = [] if args.route_only else [int(b) for b in args.beats.split(",")]
        if args.route_only:
            page.screenshot(path=str(frames / "route-spawn.png"))
            run("+forward")
            time.sleep(2.0)
            run("-forward")
            time.sleep(1.0)
            page.screenshot(path=str(frames / "route-walked.png"))
        for beat in beats:
            run(f"range_beat {beat}")
            time.sleep(args.settle)
            page.screenshot(path=str(frames / f"beat-{beat}-before.png"))
            if beat == WALK_BEAT:
                # Into E's hull (stops), a short slide to the left past
                # its leaned head (the boxes do not stop it), then
                # forward into the wide crate (stops). Holds are counted
                # in raw host frames (about 48 ms of game time each), not
                # wall seconds: software GL frame times vary, so wall
                # sleeps do not reproduce the walk.
                run("+forward")
                wait_frames(14)
                page.screenshot(path=str(frames / f"beat-{beat}-hull.png"))
                run("+moveleft")
                wait_frames(SLIDE_FRAMES)
                run("-moveleft")
                page.screenshot(path=str(frames / f"beat-{beat}-past-boxes.png"))
                wait_frames(30)
                page.screenshot(path=str(frames / f"beat-{beat}-crate.png"))
                run("-forward")
            else:
                run("+attack")
                time.sleep(0.15)
                run("-attack")
                # Game time runs ahead of wall time under software GL,
                # so the HUD line (FEEDBACK_MS) is shot immediately.
            page.screenshot(path=str(frames / f"beat-{beat}-after.png"))
            if beat != WALK_BEAT:
                time.sleep(1.0)
        time.sleep(1)
        video = page.video.path() if page.video else None
        context.close()
        browser.close()
    server.shutdown()
    (args.out / "console.log").write_text("\n".join(console) + "\n")
    print("video:", video)
    print("frames:", frames)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
