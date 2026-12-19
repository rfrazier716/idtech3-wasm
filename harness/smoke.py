#!/usr/bin/env python3
"""Phase 0 smoke test: serve dist/, load in headless Chromium,
assert the engine boots (console markers) and screenshot it.

Usage: .venv/bin/python harness/smoke.py [dist-dir]
Env: CHROME_HEADLESS_SHELL=/path/to/chrome-headless-shell
"""
import os
import subprocess
import sys
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
DIST = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "dist"
OUT = ROOT / "harness" / "out"
OUT.mkdir(parents=True, exist_ok=True)
PORT = 8931


def main() -> int:
    if not (DIST / "ioquake3.html").exists():
        print(f"no build in {DIST}; run ./tools/build.sh first", file=sys.stderr)
        return 2

    server = subprocess.Popen(
        [sys.executable, "-m", "http.server", str(PORT), "-d", str(DIST)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    try:
        time.sleep(1)
        console: list[str] = []
        with sync_playwright() as p:
            exe = os.environ.get("CHROME_HEADLESS_SHELL")
            browser = p.chromium.launch(
                executable_path=exe,
                args=[
                    "--use-gl=angle", "--use-angle=swiftshader",
                    "--enable-unsafe-swiftshader", "--no-sandbox",
                    "--autoplay-policy=no-user-gesture-required",
                    "--run-all-compositor-stages-before-draw",
                    "--disable-threaded-animation",
                    "--disable-threaded-scrolling",
                ],
            )
            page = browser.new_page(viewport={"width": 800, "height": 600})
            page.on("console", lambda m: console.append(m.text))
            page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))
            # OpenArena timedemo: deterministic replay, the harness's
            # golden-test primitive. + must be %2b-encoded.
            page.goto(
                f"http://localhost:{PORT}/ioquake3.html"
                "?com_basegame=baseoa"
                ""
            )
            page.wait_for_timeout(30000)
            page.screenshot(path=str(OUT / "smoke.png"))
            browser.close()

        (OUT / "smoke-console.log").write_text("\n".join(console))
        text = "\n".join(console)
        print(text[-3000:])
        # Engine boot markers. Without game data it will complain about
        # missing pk3s; that still proves the Wasm engine runs.
        booted = any(m in text for m in ("ioquake3", "Q3", "pak0", "FS_Startup"))
        print("SMOKE:", "engine booted" if booted else "no boot markers found")
        return 0 if booted else 1
    finally:
        server.terminate()


if __name__ == "__main__":
    raise SystemExit(main())
