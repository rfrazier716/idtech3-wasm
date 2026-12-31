#!/usr/bin/env python3
"""Flip-page smoke: serve dist, boot raw.html in
Firefox, wait for the UI guest main-menu log, screenshot.
Beside harness/smoke.py, which smokes the Emscripten page.
Usage: .venv/bin/python harness/raw-page-smoke.py
"""
import argparse, functools, http.server, os, socket, sys, threading, time, urllib.parse
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "harness" / "out"
OUT.mkdir(exist_ok=True)

def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0)); return s.getsockname()[1]

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exec", default="", help="command line for raw.html ?exec=")
    ap.add_argument("--wait-log", default="main menu active")
    ap.add_argument("--min-frames", type=int, default=120)
    ap.add_argument("--timeout", type=int, default=60)
    ap.add_argument("--shot", default="raw-page.png")
    args = ap.parse_args()
    if not os.environ.get("DISPLAY"):
        os.execvp("xvfb-run", ["xvfb-run", "-a", sys.executable, __file__, *sys.argv[1:]])
    port = free_port()
    # Minimal harness pack as pak0 when present: the full
    # OpenArena set is 366MB of fetch plus OPFS writes,
    # which is the product path but not a smoke.
    serve = ROOT / "dist-debug"
    harness_pack = ROOT / "dist" / "baseoa" / "harness.pk3"
    if harness_pack.exists():
        serve = OUT / "raw-serve"
        (serve / "baseoa").mkdir(parents=True, exist_ok=True)
        for name in ("raw.html", "host.js", "host_web.wasm", "engine-client.js", "engine-worker-core.js", "engine-worker.js", "jank.js", "capture.js"):
            link = serve / name
            link.unlink(missing_ok=True)
            link.symlink_to(ROOT / "dist-debug" / name)
        link = serve / "baseoa" / "pak0.pk3"
        link.unlink(missing_ok=True)
        link.symlink_to(harness_pack)
    handler = functools.partial(http.server.SimpleHTTPRequestHandler,
                                directory=str(serve))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    console = []
    with sync_playwright() as p:
        browser = p.firefox.launch(headless=False,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={"webgl.force-enabled": True,
                "webgl.disabled": False, "gfx.webrender.software": True,
                "layers.acceleration.disabled": True})
        page = browser.new_page(viewport={"width": 800, "height": 600})
        page.on("console", lambda m: console.append(m.text))
        page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))
        page.goto(f"http://127.0.0.1:{port}/raw.html" + (("?exec=" + urllib.parse.quote(args.exec)) if args.exec else ""))
        deadline = time.time() + args.timeout
        state = {}
        while time.time() < deadline:
            state = page.evaluate("""() => ({
                frames: window.__rawHost?.frames() ?? 0,
                presents: window.__rawHost?.browserHost.presentCount() ?? 0,
                status: document.getElementById('status').textContent,
                logs: window.__rawHost?.logs ?? [],
            })""")
            if any(args.wait_log in l for l in state["logs"]) and state["frames"] > args.min_frames:
                break
            time.sleep(1)
        print("state:", state)
        page.screenshot(path=str(OUT / args.shot))
        browser.close()
    server.shutdown()
    for line in console[-20:]:
        print("console:", line)
    ok = any(args.wait_log in l for l in state.get("logs", []))
    print("raw page smoke:", "PASS" if ok else "FAIL")
    return 0 if ok else 1

if __name__ == "__main__":
    raise SystemExit(main())
