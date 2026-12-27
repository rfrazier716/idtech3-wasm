#!/usr/bin/env python3
"""S4b wall-clock perf + recording runner for stress-rail.

One run: boot variant pk3 headless (Firefox/llvmpipe via xvfb),
no fixedtime, rail runs in real time (sv_fps 20, 380 ticks).
Console lines are timestamped on arrival (host wall clock) so
checkpoint arrival times and total playtime are measured, and
vm-perf series lines (gate vm_perfSeries) plus r_perfCounters
frame-times-raw are captured verbatim to a JSON result.

Optional --video-dir uses Playwright page video; whether the
WebGL canvas records non-black is checked by the caller.
"""
import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parents[3]
HERE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT / "harness"))

BASE_CMDS = ["+set r_mode -1", "+set r_customwidth 800",
             "+set r_customheight 600", "+set r_postProcess 0",
             "+set r_hdr 0", "+set r_normalMapping 0",
             "+set r_specularMapping 0", "+set r_deluxeMapping 0",
             "+set r_shadows 0", "+set r_picmip 2",
             # No harness_seed: it enables a 50ms/frame virtual
             # clock (common.c), which would fake playtime.
             # stress_seed pins guest RNG determinism instead.
             "+set in_mouse 0",
             "+set in_joystick 0", "+set con_notifytime 0",
             "+set sv_maxclients 1", "+set sv_fps 20",
             "+set stress_seed 1337", "+set fs_game stressrail",
             "+set com_maxfps 0", "+set r_swapInterval 0"]


def free_port():
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run(pk3, dist, label, gate, timeout=180, video_dir=None,
        extra_cmds=(), width=800, height=600):
    import verify as verify_mod
    from playwright.sync_api import sync_playwright

    out = pathlib.Path("/tmp/stress-perf") / label
    out.mkdir(parents=True, exist_ok=True)
    overlay = verify_mod.assemble_dist(dist, out)
    cmds = list(BASE_CMDS)
    cmds[1] = f"+set r_customwidth {width}"
    cmds[2] = f"+set r_customheight {height}"
    cmds += ["+set r_perfCounters 1",
             f"+set vm_perfSeries {1 if gate else 0}"]
    cmds += list(extra_cmds)
    cmds += ["+exec stress-verify.cfg"]
    url_args = "%20".join(c.replace("+", "%2b").replace(" ", "%20")
                           for c in cmds)
    port = free_port()
    server = subprocess.Popen(
        [sys.executable, "-m", "http.server", str(port),
         "-d", str(overlay)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    console = []  # (t_rel_s, line)
    t0 = time.time()
    try:
        time.sleep(1)
        with sync_playwright() as p:
            browser = p.firefox.launch(
                headless=False,
                env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
                firefox_user_prefs={
                    "webgl.force-enabled": True,
                    "webgl.disabled": False,
                    "gfx.webrender.software": True,
                    "layers.acceleration.disabled": True,
                    "layout.frame_rate": 1000,
                    "dom.requestAnimationFrame.enabled": True})
            ctx_kw = {"viewport": {"width": width, "height": height}}
            if video_dir:
                pathlib.Path(video_dir).mkdir(parents=True,
                                               exist_ok=True)
                ctx_kw["record_video_dir"] = str(video_dir)
                ctx_kw["record_video_size"] = {
                    "width": width, "height": height}
            ctx = browser.new_context(**ctx_kw)
            page = ctx.new_page()
            page.on("console",
                    lambda m: console.append((time.time() - t0, m.text)))
            page.on("pageerror",
                    lambda e: console.append(
                        (time.time() - t0, f"PAGEERROR: {e}")))

            def route(r):
                url = r.request.url
                if "ioquake3.html" in url:
                    resp = r.fetch()
                    body = resp.text().replace(
                        "ioquake3({", "window.__q3ready = ioquake3({")
                    r.fulfill(response=resp, body=body)
                elif url.endswith("/stressrail/pak0.pk3"):
                    r.fulfill(body=pathlib.Path(pk3).read_bytes(),
                              content_type="application/octet-stream")
                else:
                    r.continue_()
            page.route("**/*", route)
            page.goto(f"http://localhost:{port}/ioquake3.html"
                      f"?com_basegame=baseoa&args={url_args}")
            deadline = time.time() + timeout
            done_at = None
            while time.time() < deadline:
                page.wait_for_timeout(100)
                if any("Wrote screenshots/stress-checkpoint-380.jpg"
                       in x for _, x in console):
                    done_at = time.time() - t0
                    # let final frames/series flush
                    page.wait_for_timeout(1500)
                    break
                if any("ERROR:" in x or "CONTEXT_LOST" in x
                       for _, x in console):
                    break
            video_path = None
            if video_dir:
                try:
                    video_path = page.video.path()
                except Exception:
                    pass
            ctx.close()
            browser.close()
    finally:
        server.terminate()
    return {"label": label, "gate": gate, "done_at_s": done_at,
            "console": console, "video": str(video_path)
            if video_path else None}


def summarize(result):
    console = result["console"]
    perf = []
    pat = re.compile(
        r"vm-perf frame=(\d+) wall_ms=([\d.]+) instr_qagame=(\d+) "
        r"instr_cgame=(\d+) traps=(\d+) guest_ms=([\d.]+) "
        r"trap_ms=([\d.]+) engine_ms=([\d.]+)")
    for t, line in console:
        m = pat.search(line)
        if m:
            perf.append([t] + [float(x) for x in m.groups()])
    dts = []
    for _, line in console:
        m = re.search(r"frame-times-raw n=\d+ dt=([0-9.,]+)", line)
        if m:
            dts += [float(x) for x in m.group(1).split(",") if x]
    checkpoints = [[t, line.strip()] for t, line in console
                   if "STRESS_CHECKPOINT" in line
                   or "STRESS_CG_CHECKPOINT" in line]
    events = [[t, line.strip()] for t, line in console
              if "initialized" in line or "stressrail" in line
              or "Wrote screenshots" in line]
    return {"label": result["label"], "gate": result["gate"],
            "events": events,
            "done_at_s": result["done_at_s"],
            "video": result["video"],
            "checkpoints": checkpoints,
            "perf": perf, "frame_dts": dts,
            "console_tail": [x for _, x in console[-20:]]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--variant", default="c-c")
    ap.add_argument("--gate", type=int, default=1)
    ap.add_argument("--dist", type=pathlib.Path,
                    default=ROOT / "dist")
    ap.add_argument("--pk3-dir", type=pathlib.Path,
                    default=HERE / "build-rust")
    ap.add_argument("--out", type=pathlib.Path, required=True)
    ap.add_argument("--video-dir", type=pathlib.Path, default=None)
    ap.add_argument("--extra-cmd", action="append", default=[])
    ap.add_argument("--timeout", type=int, default=180)
    args = ap.parse_args()
    if not os.environ.get("DISPLAY") and shutil.which("xvfb-run") \
            and not os.environ.get("HARNESS_XVFB"):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1280x800x24",
             sys.executable, str(pathlib.Path(__file__).resolve())]
            + sys.argv[1:], env=env)
    pk3 = args.pk3_dir / args.variant / "pak0.pk3"
    result = run(pk3, args.dist, args.variant, args.gate,
                 timeout=args.timeout, video_dir=args.video_dir,
                 extra_cmds=args.extra_cmd)
    summary = summarize(result)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(summary))
    perf = summary["perf"]
    print(f"{args.variant} gate={args.gate} done_at="
          f"{summary['done_at_s']} perf_lines={len(perf)} "
          f"frame_dts={len(summary['frame_dts'])} "
          f"checkpoints={len(summary['checkpoints'])} "
          f"video={summary['video']}")
    for t, line in summary["checkpoints"]:
        print(f"  {t:7.2f}s {line}")
    if perf:
        walls = sorted(p[2] for p in perf)
        print(f"  wall_ms median={walls[len(walls)//2]:.2f} "
              f"max={walls[-1]:.2f}")
    return 0 if summary["done_at_s"] else 1


if __name__ == "__main__":
    sys.exit(main())
