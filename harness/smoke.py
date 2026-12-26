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
# 0: a free port per run, so deterministic checks can run side by side.
PORT = int(os.environ.get("HARNESS_PORT", "0"))


def free_port() -> int:
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]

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


def run_engine(args, cmds, dist, stop_when=None, extra_files=None,
               memfs_out=None):
    """Boot engine in browser host, return (console_lines, {shot_name: bytes}).
    stop_when(console, shot_names) -> bool ends polling early."""
    url_args = "%20".join(c.replace("+", "%2b").replace(" ", "%20") for c in cmds)
    files = [{"src": "baseoa/harness.pk3", "dst": "/baseoa"}]
    for src, dst, _local in (extra_files or []):
        files.append({"src": src, "dst": dst})
    harness_config = json.dumps({"baseoa": {"files": files}})
    port = PORT or free_port()
    server = subprocess.Popen(
        [sys.executable, "-m", "http.server", str(port), "-d", str(dist)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(1)
        console: list[str] = []
        shots: list = []
        shot_bytes: dict[str, bytes] = {}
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
                    body = resp.text().replace(
                        "ioquake3({", "window.__q3ready = ioquake3({")
                    r.fulfill(response=resp, body=body)
                elif extra_files and any(url.endswith("/" + src)
                                         for src, _d, _l in extra_files):
                    src, _dst, local = next(
                        e for e in extra_files if url.endswith("/" + e[0]))
                    r.fulfill(body=Path(local).read_bytes(),
                              content_type="application/octet-stream")
                elif url.endswith("ioquake3-config.json") and not args.full:
                    r.fulfill(content_type="application/json",
                              body=harness_config)
                else:
                    r.continue_()
            page.route("**/*", route)
            page.goto(f"http://localhost:{port}/ioquake3.html"
                      f"?com_basegame=baseoa&args={url_args}")
            deadline = time.time() + args.timeout
            while time.time() < deadline:
                page.wait_for_timeout(1000)
                try:
                    shots = page.evaluate(FIND_SHOTS_JS)
                except Exception:
                    shots = []
                names = [Path(x[0]).name for x in shots]
                if stop_when is not None:
                    if stop_when(console, names):
                        break
                elif shots:
                    break
                if any("ERROR:" in line or "CONTEXT_LOST" in line
                       for line in console):
                    break
            for memfs_path in (memfs_out or {}):
                try:
                    b64 = page.evaluate(READ_FILE_JS, memfs_path)
                    memfs_out[memfs_path] = base64.b64decode(b64)
                except Exception:
                    pass
            for memfs_path, _size in shots:
                try:
                    b64 = page.evaluate(READ_FILE_JS, memfs_path)
                    shot_bytes[Path(memfs_path).name] = base64.b64decode(b64)
                except Exception:
                    pass
            browser.close()
        return console, shot_bytes
    finally:
        server.terminate()


def parse_ledger(console):
    out = []
    for line in console:
        i = line.find("HARNESS_LEDGER ")
        if i >= 0:
            try:
                out.append(json.loads(line[i + 15:]))
            except json.JSONDecodeError:
                pass
    return out


def ledger_diff(a, b, path=""):
    """Semantic diff: discrete exact, floats within 1e-3. Returns list."""
    diffs = []
    if isinstance(a, float) or isinstance(b, float):
        if abs(float(a) - float(b)) > 1e-3:
            diffs.append(f"{path}: {a} != {b}")
    elif isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                diffs.append(f"{path}.{k}: missing in one run")
            else:
                diffs += ledger_diff(a[k], b[k], f"{path}.{k}")
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            diffs.append(f"{path}: len {len(a)} != {len(b)}")
        for i, (x, y) in enumerate(zip(a, b)):
            diffs += ledger_diff(x, y, f"{path}[{i}]")
    elif a != b:
        diffs.append(f"{path}: {a!r} != {b!r}")
    return diffs


def screenshot_diff(pa: Path, pb: Path):
    from PIL import Image
    ia = Image.open(pa).convert("L"); ib = Image.open(pb).convert("L")
    if ia.size != ib.size:
        return None
    a, b = ia.tobytes(), ib.tobytes()
    mad = sum(abs(x - y) for x, y in zip(a, b)) / len(a)
    frac = sum(1 for x, y in zip(a, b) if abs(x - y) > 16) / len(a)
    return mad, frac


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
    ap.add_argument("--seeded-playback", action="store_true",
                    help="seeded deterministic demo playback, run twice, diff ledgers+screenshots")
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--samples", type=int, default=20,
                    help="state+screenshot samples (every 30 frames) for seeded playback")
    ap.add_argument("--bot-status", action="store_true",
                    help="bot match + status/console screenshots (M7.1b)")
    ap.add_argument("--label", default="smoke",
                    help="screenshot label for --bot-status (off|on)")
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

    if args.seeded_playback:
        # Pin everything: fixedtime 50 matches timedemo's deterministic
        # 50ms/frame serverTime steps; harness_seed pins engine rand();
        # harness_ledger turns on state/sound sampling in-engine.
        cmds += ["+set fixedtime 50", "+set timedemo 1",
                 f"+set harness_seed {args.seed}", "+set harness_ledger 1",
                 "+demo demo088-test1"]
        ledgers, shot_sets = [], []
        for run in (1, 2):
            def done(console, names, want=args.samples):
                states = sum(1 for l in console
                             if "HARNESS_LEDGER" in l and '"type":"state"' in l)
                return states >= want and len(names) >= want
            console, shots = run_engine(args, cmds, dist, stop_when=done)
            (OUT / f"seeded-console-run{run}.log").write_text("\n".join(console))
            ledger = parse_ledger(console)
            # Trim to the sampled window: keep events up to last state sample
            states = [e for e in ledger if e["type"] == "state"][:args.samples]
            last_frame = states[-1]["frame"] if states else 0
            ledger = [e for e in ledger if e["frame"] <= last_frame]
            ledgers.append(ledger); shot_sets.append(shots)
            with open(OUT / f"ledger-run{run}.jsonl", "w") as f:
                for e in ledger:
                    f.write(json.dumps(e) + "\n")
            for name, data in sorted(shots.items()):
                (OUT / f"seeded-run{run}-{name}").write_bytes(data)
            sounds = sum(1 for e in ledger if e["type"] == "sound")
            print(f"run{run}: {len(states)} state samples, {sounds} sound events, "
                  f"{len(shots)} screenshots, last frame {last_frame}")
        diffs = ledger_diff(ledgers[0], ledgers[1], "ledger")
        print(f"ledger diff: {len(diffs)} differences")
        for d in diffs[:20]:
            print(" ", d)
        ok = not diffs and len([e for e in ledgers[0] if e["type"] == "state"]) >= args.samples
        names = sorted(set(shot_sets[0]) & set(shot_sets[1]))[:args.samples]
        print(f"screenshot pairs: {len(names)}")
        for name in names:
            d = screenshot_diff(OUT / f"seeded-run1-{name}",
                                OUT / f"seeded-run2-{name}")
            if d is None:
                print(f"  {name}: size mismatch"); ok = False; continue
            mad, frac = d
            print(f"  {name}: mean|diff| {mad:.3f}, pixels>16 {frac:.4f}")
            if mad > 2.0 or frac > 0.02:
                ok = False
        if len(names) < args.samples:
            ok = False
        print("SEEDED PLAYBACK:", "pass" if ok else "FAIL")
        return 0 if ok else 1

    if args.bot_status:
        # [gate] M7.1b bot/status screenshot route. C behavior:
        # status is the local server table (sv_ccmds.c SV_Status_f),
        # toggleconsole flips KEYCATCH_CONSOLE and the console
        # animates at scr_conspeed (cl_console.c), +scores is the
        # cgame scoreboard command. Old shape: smoke had menu/map/
        # timedemo only, so bot/status pairs could not be produced.
        # New shape asserts both shots non-black, the status table
        # header/map/all four bots in console, and no unknown
        # +scores; a cfg without bots/status fails those asserts.
        # No golden, volume, or fault change.
        bots = [("Angelyss", 2), ("Beret", 3), ("Sarge", 4),
                ("Penguin", 5)]
        player = [("+forward", 30), ("+left", 12), ("-left", 25),
                  ("+attack", 40), ("+moveup", 4), ("-moveup", 30),
                  ("-attack", 10), ("+right", 20), ("-right", 40),
                  ("+moveleft", 25), ("-moveleft", 10),
                  ("-forward", 15), ("+back", 25), ("-back", 5),
                  ("+left", 34), ("-left", 5), ("+forward", 30),
                  ("+attack", 20), ("-attack", 20)]
        lines = ["set sv_fps 20", "set sv_pure 0",
                 "set sv_maxclients 8", "set g_gametype 0",
                 "set g_doWarmup 0", "set fraglimit 0",
                 "set timelimit 0", "set bot_enable 1",
                 "set bot_minplayers 0", "map aggressor", "wait 5"]
        for name, skill in bots:
            lines += [f"addbot {name} {skill}", "wait 5"]
        lines += ["team free", "wait 5"]
        for command, frames in player:
            lines += [command, f"wait {frames}"]
        lines += ["+scores", "wait 10",
                  f"screenshotJPEG shot-{args.label}-bots", "wait 2",
                  "-scores", "set scr_conspeed 100", "toggleconsole",
                  "status", "wait 10",
                  f"screenshotJPEG shot-{args.label}-status", "wait 2",
                  "echo HARNESS_BOT_STATUS_DONE"]
        cfg = OUT / "bot-status.cfg"
        cfg.write_text("\n".join(lines) + "\n")
        cmds += ["+set fixedtime 50", "+set harness_seed 1337",
                 "+set in_mouse 0", "+set in_joystick 0",
                 "+exec bot-status.cfg"]
        console, shots = run_engine(
            args, cmds, dist,
            extra_files=[("bot-status.cfg", "/baseoa", str(cfg))],
            stop_when=lambda con, names: any(
                "HARNESS_BOT_STATUS_DONE" in x for x in con))
        text = "\n".join(console)
        m71 = OUT / "m71"
        m71.mkdir(parents=True, exist_ok=True)
        (m71 / f"bot-status-{args.label}.log").write_text(text)
        ok = True
        for kind in ("bots", "status"):
            name = f"shot-{args.label}-{kind}.jpg"
            if name not in shots:
                print(f"missing screenshot {name}")
                ok = False
                continue
            path = m71 / name
            path.write_bytes(shots[name])
            frac = nonblack_fraction(path)
            print(f"screenshot: {path} {path.stat().st_size} bytes, "
                  f"non-black fraction {frac:.3f}")
            ok = ok and frac > 0.01
        for needle in ["map: aggressor", "cl score ping name"] + \
                [name for name, _ in bots]:
            if needle not in text:
                print(f"console missing {needle!r}")
                ok = False
        if 'Unknown command "+scores"' in text:
            print("+scores unknown; scoreboard shot is not evidence")
            ok = False
        print("BOT-STATUS:", "pass" if ok else "FAIL")
        return 0 if ok else 1

    if args.timedemo:
        cmds += ["+set timedemo 1", "+demo demo088-test1"]
    elif args.map:
        # Pin time and seed so map screenshots are deterministic and
        # comparable left/right between builds (animation phase, item
        # bob, and particles otherwise drift with wall time).
        cmds += ["+set fixedtime 50", f"+set harness_seed {args.seed}",
                 f"+map {args.map}"]
    else:
        cmds += ["+set fixedtime 50", f"+set harness_seed {args.seed}"]
    cmds += [f"+wait {args.wait_frames}", "+screenshotJPEG harness-smoke"]
    console, shots = run_engine(args, cmds, dist)
    text = "\n".join(console)
    (OUT / "smoke-console.log").write_text(text)
    booted = "Common Initialization Complete" in text
    print("booted:", booted)
    for line in console:
        if "ERROR" in line or "Wrote screenshots" in line:
            print(line)
    shot_path = None
    if shots:
        name = sorted(shots)[0]
        shot_path = OUT / "smoke.jpg"
        shot_path.write_bytes(shots[name])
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


if __name__ == "__main__":
    raise SystemExit(main())
