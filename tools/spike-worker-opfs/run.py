#!/usr/bin/env python3
"""SPIKE (#168 slice 0): throwaway. Slice 3 replaces or deletes this.

Drives index.html + worker.js under the harness browser conditions
(harness/smoke.py _launch_browser). Plain static server, no COOP/COEP.

Usage: python3 tools/spike-worker-opfs/run.py [--browser firefox|chromium]
Re-execs under xvfb-run for Firefox when DISPLAY is unset.
"""
import argparse, functools, io, json, os, shutil, sys, threading
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE.parent.parent / "harness" / "out" / "spike-worker-opfs"


def launch(p, browser):
    if browser == "firefox":
        return p.firefox.launch(
            headless=False,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={
                "webgl.force-enabled": True, "webgl.disabled": False,
                "gfx.webrender.software": True,
                "layers.acceleration.disabled": True})
    return p.chromium.launch(
        executable_path=os.environ.get("CHROME_HEADLESS_SHELL"),
        args=["--use-gl=angle", "--use-angle=swiftshader",
              "--enable-unsafe-swiftshader", "--no-sandbox"])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--browser", default="firefox")
    args = ap.parse_args()
    if args.browser == "firefox" and not os.environ.get("DISPLAY"):
        xvfb = shutil.which("xvfb-run")
        if xvfb:
            os.execv(xvfb, [xvfb, "-a", sys.executable, *sys.argv])
    from playwright.sync_api import sync_playwright
    from PIL import Image

    class Quiet(SimpleHTTPRequestHandler):
        def log_message(self, *a): pass
    srv = ThreadingHTTPServer(("127.0.0.1", 0),
                              functools.partial(Quiet, directory=str(HERE)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    OUT.mkdir(parents=True, exist_ok=True)
    shot = OUT / f"{args.browser}-canvas.png"
    report = {"browser": args.browser}
    with sync_playwright() as p:
        b = launch(p, args.browser)
        report["version"] = b.version
        page = b.new_page(viewport={"width": 400, "height": 400})
        page.on("console", lambda m: report.setdefault("console", []).append(m.text))
        page.on("pageerror", lambda e: report.setdefault("pageerrors", []).append(str(e)))
        page.goto(f"http://127.0.0.1:{srv.server_address[1]}/index.html")
        page.wait_for_function("window.__spike !== null", timeout=30000)
        report["worker"] = page.evaluate("window.__spike")
        page.wait_for_timeout(500)
        page.locator("#c").screenshot(path=str(shot))
        b.close()
    img = Image.open(shot).convert("RGB")
    w, h = img.size
    got = {"bottomLeft": img.getpixel((w // 4, 3 * h // 4)),
           "topRight": img.getpixel((3 * w // 4, h // 4)),
           "topLeft": img.getpixel((w // 4, h // 4))}
    want = {"bottomLeft": (255, 0, 0), "topRight": (0, 255, 0),
            "topLeft": (0, 0, 255)}
    report["presentation"] = {"pass": got == want, "got": got, "want": want,
                              "screenshot": str(shot)}
    print(json.dumps(report, indent=2, default=str))
    w_ = report["worker"]
    ok = (w_.get("webgl", {}).get("pass") and w_.get("opfs", {}).get("pass")
          and w_.get("raf", {}).get("pass") and report["presentation"]["pass"])
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
