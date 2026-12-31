#!/usr/bin/env python3
"""Seeded frame-locked screenshots in the raw page: the
demo runs under harness_seed and fixedtime, wait counts
command-buffer executions, and screenshotJPEG captures at
named demo frames. Two runs must produce byte-identical
pairs. Serves dist with the harness pack as pak0.
Usage: .venv/bin/python harness/raw-seeded.py
"""
import base64, functools, http.server, io, os, socket, sys, threading, time, urllib.parse
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
from PIL import Image  # noqa: E402
from playwright.sync_api import sync_playwright  # noqa: E402

OUT = ROOT / "harness/out/raw-seeded"
EXEC = ("set harness_seed 1337;set cl_noprint 1;set fixedtime 50;"
        "set timedemo 1;demo demo088-test1;wait 240;"
        "screenshotJPEG seeded-1;wait 240;screenshotJPEG seeded-2;"
        "echo SEEDED_DONE")


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0)); return s.getsockname()[1]


def run_once(port):
    console = []
    with sync_playwright() as p:
        browser = p.firefox.launch(headless=False,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={"webgl.force-enabled": True, "webgl.disabled": False,
                "gfx.webrender.software": True, "layers.acceleration.disabled": True})
        page = browser.new_page(viewport={"width": 640, "height": 480})
        page.on("console", lambda m: console.append(m.text))
        page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))
        page.goto(f"http://127.0.0.1:{port}/raw.html?exec=" + urllib.parse.quote(EXEC))
        deadline = time.time() + 240
        state = {}
        while time.time() < deadline:
            state = page.evaluate("""() => ({
                frames: window.__rawHost?.frames() ?? 0,
                logs: window.__rawHost?.logs ?? [],
                shots: Object.keys(window.__rawHost?.shots ?? {}),
            })""")
            if any("SEEDED_DONE" in l for l in state["logs"]):
                break
            time.sleep(2)
        shots = page.evaluate("() => window.__rawHost?.shots ?? {}")
        logs = state.get("logs", [])
        browser.close()
    return state.get("frames", 0), logs, shots, console


def main():
    if not os.environ.get("DISPLAY"):
        os.execvp("xvfb-run", ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
                               sys.executable, __file__, *sys.argv[1:]])
    OUT.mkdir(parents=True, exist_ok=True)
    serve = OUT / "serve"
    (serve / "baseoa").mkdir(parents=True, exist_ok=True)
    for name in ("raw.html", "host.js", "host_web.wasm", "engine-client.js", "engine-worker-core.js", "engine-worker.js", "jank.js", "capture.js"):
        link = serve / name
        link.unlink(missing_ok=True)
        link.symlink_to(ROOT / "dist-debug" / name)
    link = serve / "baseoa/pak0.pk3"
    link.unlink(missing_ok=True)
    link.symlink_to(ROOT / "dist/baseoa/harness.pk3")
    port = free_port()
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(serve))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    runs = [run_once(port), run_once(port)]
    server.shutdown()
    errors = []
    decoded = []
    for i, (frames, logs, shots, console) in enumerate(runs):
        (OUT / f"run{i + 1}.log").write_text("\n".join(logs + console))
        print(f"run {i + 1}: frames {frames} shots {sorted(shots)}")
        pair = {}
        for name in ("seeded-1.jpg", "seeded-2.jpg"):
            if name not in shots:
                errors.append(f"run {i + 1} missing {name}")
                continue
            raw = base64.b64decode(shots[name])
            (OUT / f"run{i + 1}-{name}").write_bytes(raw)
            img = Image.open(io.BytesIO(raw)).convert("RGB")
            extrema = img.convert("L").getextrema()
            print(f"run {i + 1} {name}: {len(raw)} bytes {img.size} luma {extrema}")
            if extrema[1] - extrema[0] < 16:
                errors.append(f"run {i + 1} {name} looks blank")
            pair[name] = raw
        decoded.append(pair)
    if len(decoded) == 2 and all(len(p) == 2 for p in decoded):
        for name in ("seeded-1.jpg", "seeded-2.jpg"):
            same = decoded[0][name] == decoded[1][name]
            print(f"{name}: identical across runs: {same}")
            if not same:
                errors.append(f"{name} differs across runs")
        if decoded[0]["seeded-1.jpg"] == decoded[0]["seeded-2.jpg"]:
            errors.append("seeded-1 and seeded-2 are the same picture")
    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("RAW SEEDED CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
