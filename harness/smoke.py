#!/usr/bin/env python3
"""Phase 0 smoke test: boot OpenArena headless, capture an in-engine
screenshot, verify it is not black.

Playwright is the browser host (WebGL canvas, FS access); the
screenshot itself is taken by the engine (`screenshotJPEG` console
command injected via URL args) and read out of MEMFS through the
exported Emscripten FS. Page screenshots of a WebGL canvas without
preserveDrawingBuffer come back black, so we never use them.

By default only the minimal harness pack is loaded
(tools/make-harness-pack.py, ~19MB) instead of the full 366MB
OpenArena set. Pass --full for the complete asset set, --map to load
a map before screenshotting, --timedemo for demo playback.

Usage: .venv/bin/python harness/smoke.py [--full] [--map aggressor]
Env: CHROME_HEADLESS_SHELL=/path/to/chrome-headless-shell

Browser: Firefox on Mesa llvmpipe by default. Chromium's SwiftShader
Vulkan segfaults (libvk_swiftshader, null deref) ~0.5s after menu
init on this engine, in headless-shell and full Chrome, versions
138-161, every ANGLE backend (all fall back to SwiftShader here);
context is lost before any queued screenshot/map load completes.
Firefox + llvmpipe renders correctly, including the second R_Init
on map/demo load. Firefox needs a display for llvmpipe WebGL, so
with no DISPLAY we re-exec under xvfb-run when available.
--browser chromium keeps the old path for comparison.
"""
import argparse
import base64
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "harness" / "out"
PORT = 8931

FIND_SHOTS_JS = """async () => {
  const m = await window.__q3ready;
  const out = [];
  const walk = (d, dep) => {
    let es; try { es = m.FS.readdir(d); } catch (e) { return; }
    for (const e of es) {
      if (e === '.' || e === '..') continue;
      const p = (d === '/' ? '' : d) + '/' + e;
      let st; try { st = m.FS.stat(p); } catch (e) { continue; }
      if (m.FS.isDir(st.mode)) { if (dep < 9) walk(p, dep + 1); }
      else if (/screenshots\\/.*\\.(jpg|tga)$/i.test(p)) out.push([p, st.size]);
    }
  };
  walk('/', 0);
  return out;
}"""

READ_FILE_JS = """async (path) => {
  const m = await window.__q3ready;
  const d = m.FS.readFile(path);
  let s = '';
  for (let i = 0; i < d.length; i += 8192)
    s += String.fromCharCode.apply(null, d.subarray(i, i + 8192));
  return btoa(s);
}"""


def nonblack_fraction(path: Path) -> float:
    from PIL import Image
    img = Image.open(path).convert("L")
    px = img.tobytes()
    return sum(1 for v in px if v > 16) / len(px)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dist", default=str(ROOT / "dist"))
    ap.add_argument("--full", action="store_true",
                    help="load full OpenArena pk3 set instead of harness pack")
    ap.add_argument("--map", default=None, help="load this map before screenshot")
    ap.add_argument("--timedemo", action="store_true",
                    help="play demo088-test1 timedemo instead of menu/map")
    ap.add_argument("--wait-frames", type=int, default=240,
                    help="engine frames to wait before screenshot")
    ap.add_argument("--timeout", type=int, default=180)
    ap.add_argument("--browser", choices=["firefox", "chromium"],
                    default=os.environ.get("HARNESS_BROWSER", "firefox"))
    args = ap.parse_args()
    if (args.browser == "firefox" and not os.environ.get("DISPLAY")
            and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
             sys.executable, str(Path(__file__).resolve())] + sys.argv[1:],
            env=env)
    dist = Path(args.dist)
    OUT.mkdir(parents=True, exist_ok=True)
    if not (dist / "ioquake3.html").exists():
        print(f"no build in {dist}; run ./tools/build.sh first", file=sys.stderr)
        return 2
    if not args.full and not (dist / "baseoa" / "harness.pk3").exists():
        print("no harness pack; run ./tools/fetch-assets.sh && "
              "./tools/make-harness-pack.py", file=sys.stderr)
        return 2

    # Console commands injected at startup. `wait N` steps the command
    # buffer N frames: the primitive ledger replay stepping builds on.
    cmds = ["+set r_mode -1", "+set r_customwidth 800", "+set r_customheight 600",
            "+set r_postProcess 0", "+set r_hdr 0", "+set r_normalMapping 0",
            "+set r_specularMapping 0", "+set r_deluxeMapping 0", "+set r_shadows 0",
            "+set r_picmip 2"]
    if args.timedemo:
        cmds += ["+set timedemo 1", "+demo demo088-test1"]
    elif args.map:
        cmds += [f"+map {args.map}"]
    cmds += [f"+wait {args.wait_frames}", "+screenshotJPEG harness-smoke"]
    url_args = "%20".join(c.replace("+", "%2b").replace(" ", "%20") for c in cmds)

    harness_config = json.dumps({"baseoa": {"files": [
        {"src": "baseoa/harness.pk3", "dst": "/baseoa"}]}})

    server = subprocess.Popen(
        [sys.executable, "-m", "http.server", str(PORT), "-d", str(dist)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(1)
        console: list[str] = []
        shots: list = []
        with sync_playwright() as p:
            if args.browser == "firefox":
                browser = p.firefox.launch(
                    headless=False,
                    env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
                    firefox_user_prefs={
                        "webgl.force-enabled": True,
                        "webgl.disabled": False,
                        "gfx.webrender.software": True,
                        "layers.acceleration.disabled": True})
            else:
                browser = p.chromium.launch(
                    executable_path=os.environ.get("CHROME_HEADLESS_SHELL"),
                    args=["--use-gl=angle", "--use-angle=swiftshader",
                          "--enable-unsafe-swiftshader", "--no-sandbox",
                          "--autoplay-policy=no-user-gesture-required",
                          "--disable-gpu-watchdog",
                          "--gpu-watchdog-timeout-seconds=120"])
            page = browser.new_page(viewport={"width": 800, "height": 600})
            page.on("console", lambda m: console.append(m.text))
            page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))

            def route(r):
                url = r.request.url
                if "ioquake3.html" in url:
                    resp = r.fetch()
                    # Expose the Emscripten module so the harness can
                    # read screenshots out of MEMFS via exported FS.
                    body = resp.text().replace(
                        "ioquake3({", "window.__q3ready = ioquake3({")
                    r.fulfill(response=resp, body=body)
                elif url.endswith("ioquake3-config.json") and not args.full:
                    r.fulfill(content_type="application/json",
                              body=harness_config)
                else:
                    r.continue_()
            page.route("**/*", route)
            page.goto(f"http://localhost:{PORT}/ioquake3.html"
                      f"?com_basegame=baseoa&args={url_args}")
            deadline = time.time() + args.timeout
            while time.time() < deadline:
                page.wait_for_timeout(2000)
                try:
                    shots = page.evaluate(FIND_SHOTS_JS)
                except Exception:
                    shots = []
                if shots:
                    break
                if any("ERROR:" in line or "CONTEXT_LOST" in line
                       for line in console):
                    break
            shot_path = None
            if shots:
                memfs_path = shots[0][0]
                b64 = page.evaluate(READ_FILE_JS, memfs_path)
                shot_path = OUT / "smoke.jpg"
                shot_path.write_bytes(base64.b64decode(b64))
            browser.close()

        text = "\n".join(console)
        (OUT / "smoke-console.log").write_text(text)
        booted = "Common Initialization Complete" in text
        print("booted:", booted)
        for line in console:
            if "ERROR" in line or "Wrote screenshots" in line:
                print(line)
        if shot_path and shot_path.exists():
            frac = nonblack_fraction(shot_path)
            print(f"screenshot: {shot_path} {shot_path.stat().st_size} bytes, "
                  f"non-black fraction {frac:.3f}")
            ok = booted and frac > 0.01  # OA menu is mostly black (~4% lit)
        else:
            print("screenshot: none captured")
            ok = False
        print("SMOKE:", "pass" if ok else "FAIL")
        return 0 if ok else 1
    finally:
        server.terminate()


if __name__ == "__main__":
    raise SystemExit(main())
