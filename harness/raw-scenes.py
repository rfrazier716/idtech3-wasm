#!/usr/bin/env python3
"""Renderer-scenes goldens in the raw page: same corpus,
same golden.json, drawn by the raw composition instead of
the harness reference. Serves dist with the harness
pack as pak0 and the generated scenes pack as pak1-maps,
runs scenes.cfg through ?exec=, collects screenshotJPEG
bytes from window.__rawHost.shots, compares with golden.
Usage: .venv/bin/python harness/raw-scenes.py [--only NAME]
"""
import argparse, base64, functools, http.server, io, os, socket, sys, threading, time, urllib.parse, zipfile
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "harness/checks/renderer-scenes"))
sys.path.insert(0, str(ROOT / "harness"))
import check as scenes_check  # noqa: E402
import scenes  # noqa: E402
from PIL import Image  # noqa: E402
from playwright.sync_api import sync_playwright  # noqa: E402

OUT = ROOT / "harness/out/raw-scenes"


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0)); return s.getsockname()[1]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--only", action="append")
    ap.add_argument("--timeout", type=int, default=300)
    args = ap.parse_args()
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
    harness = ROOT / "dist/baseoa/harness.pk3"
    with zipfile.ZipFile(harness) as pack:
        corpus = scenes.corpus(pack, False)
        if args.only:
            corpus = [s for s in corpus if any(x in s.name for x in args.only)]
        scenes_check.write_pack(serve / "baseoa/pak1-maps.pk3", pack, corpus, False)
    with zipfile.ZipFile(serve / "baseoa/pak1-maps.pk3", "a") as z:
        z.writestr("scenes.cfg", scenes_check.script(corpus))
    link = serve / "baseoa/pak0.pk3"
    link.unlink(missing_ok=True)
    link.symlink_to(harness)
    startup = ";".join(f"set {k} {v}" for k, v in scenes_check.STARTUP.items()) + os.environ.get("RAW_EXTRA_SET", "")
    exec_line = startup + ";exec scenes.cfg"
    port = free_port()
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(serve))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    console = []
    with sync_playwright() as p:
        browser = p.firefox.launch(headless=False,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={"webgl.force-enabled": True, "webgl.disabled": False,
                "gfx.webrender.software": True, "layers.acceleration.disabled": True})
        page = browser.new_page(viewport={"width": 640, "height": 480})
        page.on("console", lambda m: console.append(m.text))
        page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))
        page.goto(f"http://127.0.0.1:{port}/raw.html?exec=" + urllib.parse.quote(exec_line))
        deadline = time.time() + args.timeout
        state = {}
        while time.time() < deadline:
            state = page.evaluate("""() => ({
                frames: window.__rawHost?.frames() ?? 0,
                logs: window.__rawHost?.logs ?? [],
                shots: Object.keys(window.__rawHost?.shots ?? {}),
            })""")
            if any("HARNESS_SCENES_DONE" in l for l in state["logs"]):
                break
            time.sleep(2)
        print("frames", state.get("frames"), "shots", len(state.get("shots", [])))
        shots = page.evaluate("() => window.__rawHost?.shots ?? {}")
        logs = state.get("logs", [])
        page.screenshot(path=str(OUT / "raw-scenes-last.png"))
        browser.close()
    server.shutdown()
    (OUT / "console.log").write_text("\n".join(logs + console))
    marks = {}
    for line in logs:
        if "HARNESS_SCENE scenes/" in line:
            name, count = line.split("scenes/")[1].split(".bin marks=")
            marks[name] = int(count)
    result, errors = {}, []
    for s in corpus:
        data = shots.get(f"{s.name}.jpg")
        if data is None or s.name not in marks:
            errors.append(f"no picture of {s.name}")
            continue
        raw = base64.b64decode(data)
        (OUT / f"{s.name}.jpg").write_bytes(raw)
        result[s.name] = (Image.open(io.BytesIO(raw)).convert("RGB"), marks[s.name])
    golden = scenes_check.load_golden()
    golden = {n: golden[n] for n in result if n in golden}
    bad = scenes_check.compare(golden, result, scenes_check.REDUCED, shrink=True)
    print(f"golden pictures: {len(golden) - len(bad)} of {len(golden)} match "
          f"({len(result)} drawn of {len(corpus)})")
    errors += [f"not the golden picture, {n}: {t}" for n, t in bad.items()]
    for e in errors[:20]:
        print("FAIL:", e, file=sys.stderr)
    print("RAW SCENES CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
