#!/usr/bin/env python3
"""Repeatable cbot jank-hunt harness and theme analyzer.

Runs N live bot matches (default 20) against dist-debug/ built with
IDT3_CBOT=1 ./tools/build.sh --debug, lets cbot drive the local player,
enables auto-jank dumps (sliding 3/min rate limit, 5 s rings + engine
telemetry), unpacks every bundle into plain rg/tail-friendly files, and
clusters events into recurring themes vs. external/system jitter and
one-offs.

Usage:
  .venv/bin/python tools/jank-hunt.py --runs 20 --duration-s 90
  .venv/bin/python tools/jank-hunt.py --analyze harness/out/jank-hunt/<session>
"""
import argparse
import base64
import datetime as dt
import functools
import io
import json
import os
import shutil
import socket
import statistics
import subprocess
import sys
import threading
import time
import urllib.parse
import zipfile
from collections import defaultdict
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DIST = ROOT / "dist-debug"
DEFAULT_OUT = ROOT / "harness" / "out" / "jank-hunt"
DEFAULT_MAPS = ["oa_dm1", "oa_shouse", "ps37ctf2"]
DEFAULT_BOTS = [("Angelyss", 2), ("Beret", 3), ("Sarge", 4), ("Penguin", 5)]

# A run can re-exec under xvfb-run when no DISPLAY is set, matching
# harness/smoke.py (Firefox + llvmpipe needs an X display).
def ensure_display() -> None:
    if os.environ.get("DISPLAY") or os.environ.get("IDT3_NO_XVFB"):
        return
    xvfb = shutil.which("xvfb-run")
    if not xvfb:
        return
    env = dict(os.environ)
    env["IDT3_NO_XVFB"] = "1"
    os.execvpe(xvfb, [xvfb, "-a", sys.executable, *sys.argv], env)


def require_cbot_debug_dist(dist: Path) -> None:
    wasm = dist / "host_web.wasm"
    if not wasm.is_file():
        raise SystemExit(
            f"no {wasm}; build first:\n"
            "  IDT3_CBOT=1 ./tools/build.sh --debug"
        )
    data = wasm.read_bytes()
    if b"CBOT active" not in data:
        raise SystemExit(
            f"{wasm} has no cbot instrument. Rebuild with:\n"
            "  IDT3_CBOT=1 ./tools/build.sh --debug"
        )
    worker = (dist / "engine-worker.js").read_text(encoding="utf-8", errors="ignore")
    if "telemetryRing" not in worker:
        raise SystemExit(
            f"{dist / 'engine-worker.js'} is missing the debug telemetry ring. Rebuild with:\n"
            "  IDT3_CBOT=1 ./tools/build.sh --debug"
        )


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, format, *args):  # noqa: A002
        return


def make_serve_handler(directory: Path, session_dir: Path, events_path: Path, lock: threading.Lock, state: dict):
    """HTTP handler that serves dist-debug/ plus POST /__jank_hunt/bundle."""
    class JankHuntHandler(SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(directory), **kwargs)

        def log_message(self, format, *args):  # noqa: A002
            msg = format % args
            print(f"  [http] {msg}", flush=True)

        def do_POST(self):
            parsed = urllib.parse.urlparse(self.path)
            if parsed.path != "/__jank_hunt/bundle":
                self.send_error(404)
                return
            length = int(self.headers.get("Content-Length") or "0")
            body = self.rfile.read(length) if length > 0 else b""
            qs = urllib.parse.parse_qs(parsed.query)
            run_index = int((qs.get("run") or ["1"])[0] or "1")
            map_name = (qs.get("map") or ["browser"])[0] or "browser"
            seed_raw = (qs.get("seed") or ["0"])[0] or "0"
            seed = int(seed_raw) if seed_raw.isdigit() else 0
            exec_cmd = (qs.get("exec") or [""])[0]
            with lock:
                state["dumps"][run_index] = state["dumps"].get(run_index, 0) + 1
                dump_index = state["dumps"][run_index]
                run_dir = session_dir / f"run-{run_index:02d}"
                dump_dir = run_dir / f"dump-{dump_index:03d}"
                run_meta = {
                    "run": run_index,
                    "map": map_name,
                    "seed": seed,
                    "exec": exec_cmd,
                }
                ev = unpack_bundle(body, dump_dir, run_meta, dump_index)
                state["events"].append(ev)
                with events_path.open("a", encoding="utf-8") as fh:
                    fh.write(json.dumps(ev, separators=(",", ":")) + "\n")
                print(
                    f"  [run {run_index:02d} dump {dump_index:03d}] "
                    f"{ev['classification']} ({ev['phase_context']}) "
                    f"frame={ev['frame']} interval={ev['interval_ms']}ms "
                    f"work={ev['work_ms']}ms dom={ev['dominant']}"
                )
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"ok":true}\n')

    return JankHuntHandler


def start_server(directory: Path) -> tuple[ThreadingHTTPServer, int]:
    port = free_port()
    handler = functools.partial(QuietHandler, directory=str(directory))
    server = ThreadingHTTPServer(("127.0.0.1", port), handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


def build_exec_commands(map_name: str, seed: int, bot_count: int, width: int, height: int) -> str:
    bots = DEFAULT_BOTS[: max(0, min(bot_count, len(DEFAULT_BOTS)))]
    parts = [
        f"set r_mode -1",
        f"set r_customwidth {width}",
        f"set r_customheight {height}",
        "set sv_pure 0",
        "set sv_maxclients 8",
        "set g_gametype 0",
        "set g_doWarmup 0",
        "set fraglimit 0",
        "set timelimit 0",
        "set bot_enable 1",
        "set bot_minplayers 0",
        "set cl_cbot 1",
        f"set cl_cbot_seed {seed}",
        "set cl_cbot_debug 1",
        f"set harness_seed {seed}",
        f"map {map_name}",
        "wait 10",
    ]
    for name, skill in bots:
        parts.append(f"addbot {name} {skill}")
        parts.append("wait 5")
    parts.append("team free")
    return ";".join(parts)


def dominant_phase(phases_ms: dict) -> str:
    if not phases_ms:
        return "none"
    return max(phases_ms.items(), key=lambda kv: kv[1])[0]


def classify_load_state(engine_rows: list[dict], trigger_frame: int | None) -> str:
    if not engine_rows:
        return "unknown"
    window = engine_rows[-30:]
    if trigger_frame is not None:
        near = [r for r in engine_rows if abs((r.get("frame") or 0) - trigger_frame) <= 30]
        if near:
            window = near
    states = {r.get("state") for r in window if r.get("state")}
    if states & {"loading", "primed", "connecting", "challenging"}:
        return "load_transition"
    maps = {r.get("map") for r in window if r.get("map")}
    if len(maps) > 1:
        return "load_transition"
    if states == {"active"}:
        return "steady_state"
    return "menu_or_other"


def unpack_bundle(bundle_bytes: bytes, dump_dir: Path, run_meta: dict, dump_index: int) -> dict:
    """Unpack a rage-shake zip into plain rg/tail-friendly files."""
    dump_dir.mkdir(parents=True, exist_ok=True)
    manifest: dict = {}
    jank_events: list[dict] = []
    engine_rows: list[dict] = []

    with zipfile.ZipFile(io.BytesIO(bundle_bytes)) as zf:
        for name in zf.namelist():
            raw = zf.read(name)
            if name == "manifest.json":
                manifest = json.loads(raw.decode("utf-8"))
            elif name == "jank.json":
                jank_events = json.loads(raw.decode("utf-8"))
                (dump_dir / "jank.json").write_bytes(raw)
            elif name == "frames.json":
                frames = json.loads(raw.decode("utf-8"))
                with (dump_dir / "frames.jsonl").open("w", encoding="utf-8") as fh:
                    for row in frames:
                        fh.write(json.dumps(row, separators=(",", ":")) + "\n")
            elif name == "engine.jsonl":
                text = raw.decode("utf-8")
                (dump_dir / "engine.jsonl").write_text(text, encoding="utf-8")
                for line in text.splitlines():
                    line = line.strip()
                    if line:
                        engine_rows.append(json.loads(line))
            else:
                (dump_dir / name).write_bytes(raw)

    event = manifest.get("jankEvent") or (jank_events[-1] if jank_events else {})
    phases = event.get("phasesMs") or {}
    dom = dominant_phase(phases)
    reads = event.get("storageReads") or []
    longest_read = max(reads, key=lambda r: r.get("durationMs", 0)) if reads else None
    interval_ms = float(event.get("intervalMs") or 0.0)
    work_ms = float(event.get("workMs") or sum(phases.values()))
    idle_ms = float(event.get("idleMs") or max(0.0, interval_ms - work_ms))
    classification = event.get("classification")
    if not classification:
        read_ms = sum(float(r.get("durationMs") or 0.0) for r in reads)
        if read_ms >= 8.0 or (interval_ms > 0 and read_ms >= interval_ms * 0.25):
            classification = "storage_io"
        elif interval_ms > 0 and work_ms >= interval_ms * 0.5:
            classification = "engine_work"
        else:
            classification = "scheduler_jitter"

    phase_context = classify_load_state(engine_rows, event.get("frame"))
    read_sig = longest_read["pack"] if longest_read else "no_read"
    heap_growth_bytes = 0
    if len(engine_rows) >= 2:
        first_heap = engine_rows[0].get("heapBytes")
        last_heap = engine_rows[-1].get("heapBytes")
        if isinstance(first_heap, (int, float)) and isinstance(last_heap, (int, float)):
            heap_growth_bytes = int(last_heap - first_heap)

    signature = f"{classification}|{phase_context}|dominant={dom}|read={read_sig}"
    summary = {
        "run": run_meta["run"],
        "dump": dump_index,
        "dump_dir": str(dump_dir),
        "map": run_meta["map"],
        "seed": run_meta["seed"],
        "frame": event.get("frame"),
        "interval_ms": round(interval_ms, 2),
        "budget_ms": round(float(event.get("budgetMs") or 0.0), 2),
        "baseline_ms": round(float(event.get("baselineMs") or 0.0), 2),
        "work_ms": round(work_ms, 2),
        "idle_ms": round(idle_ms, 2),
        "dominant": dom,
        "classification": classification,
        "phase_context": phase_context,
        "longest_read": longest_read,
        "read_count": len(reads),
        "heap_growth_bytes": heap_growth_bytes,
        "engine_samples": len(engine_rows),
        "signature": signature,
        "exec": run_meta["exec"],
    }
    manifest["jankHunt"] = summary
    (dump_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return summary


def cluster_events(events: list[dict]) -> dict:
    """Group dumps into recurring themes vs. external noise and one-offs."""
    groups: dict[str, list[dict]] = defaultdict(list)
    for ev in events:
        groups[ev["signature"]].append(ev)

    themes = []
    external_noise = []
    load_transitions = []
    one_offs = []

    for sig, items in groups.items():
        runs = sorted({it["run"] for it in items})
        maps = sorted({it["map"] for it in items})
        intervals = [float(it.get("interval_ms") or 0.0) for it in items]
        intervals_sorted = sorted(intervals)
        p95_idx = min(len(intervals_sorted) - 1, int(0.95 * (len(intervals_sorted) - 1)))
        entry = {
            "signature": sig,
            "classification": items[0]["classification"],
            "phase_context": items[0]["phase_context"],
            "dominant": items[0]["dominant"],
            "count": len(items),
            "runs_affected": len(runs),
            "runs": runs,
            "maps": maps,
            "median_interval_ms": round(statistics.median(intervals), 2),
            "p95_interval_ms": round(intervals_sorted[p95_idx], 2),
            "max_interval_ms": round(max(intervals), 2),
            "example_dumps": [it["dump_dir"] for it in items[:3]],
            "example_exec": items[0].get("exec"),
        }
        if entry["classification"] == "scheduler_jitter":
            external_noise.append(entry)
        elif entry["phase_context"] == "load_transition":
            load_transitions.append(entry)
        elif entry["runs_affected"] >= 2 or entry["count"] >= 3:
            themes.append(entry)
        else:
            one_offs.append(entry)

    key = lambda e: (-e["runs_affected"], -e["count"], -e["p95_interval_ms"])
    themes.sort(key=key)
    external_noise.sort(key=key)
    load_transitions.sort(key=key)
    one_offs.sort(key=key)

    return {
        "total_dumps": len(events),
        "total_runs": len({e["run"] for e in events}),
        "themes": themes,
        "load_transitions": load_transitions,
        "external_noise": external_noise,
        "one_offs": one_offs,
    }


def render_rca_prompt(session_dir: Path, report: dict, runs_completed: int) -> str:
    lines = [
        "# Jank Hunt RCA Prompt",
        "",
        f"Session directory: `{session_dir}`",
        f"Runs completed: {runs_completed}",
        f"Total jank dumps: {report['total_dumps']} across {report['total_runs']} runs with dumps",
        "",
        "## Instructions",
        "1. Focus on **recurring themes** below (seen across multiple runs or repeatedly in steady-state gameplay).",
        "2. Do **not** file engine issues for `external_noise` (`scheduler_jitter`, where phase work was <50% of the frame interval — likely OS, compositor, or browser scheduling stalls).",
        "3. Do **not** over-fixate on `one_offs` unless a single dump clearly reveals a deterministic bug.",
        "4. For each actionable theme, inspect its `example_dumps` (`engine.jsonl`, `frames.jsonl`, `console.log`, `jank.json`, `screenshot.png`). Use `rg` across `events.jsonl` and `run-*/dump-*/engine.jsonl` to confirm patterns.",
        "5. File **one GitHub issue per distinct root cause** with the repro (`map`, `seed`, `exec`, signature, median/p95/max ms, and `runs_affected`).",
        "6. Fix the top 1–3 root causes first, then re-run `tools/jank-hunt.py` to verify the theme drops or disappears before tackling lower-ranked items.",
        "",
        f"## Recurring Steady-State Themes ({len(report['themes'])})",
    ]
    if not report["themes"]:
        lines.append("_None detected in this session._")
    for idx, t in enumerate(report["themes"], 1):
        lines.extend([
            f"### {idx}. `{t['signature']}`",
            f"- Count: **{t['count']}** dumps across **{t['runs_affected']}** runs (maps: {', '.join(t['maps'])})",
            f"- Frame interval: median **{t['median_interval_ms']} ms**, p95 **{t['p95_interval_ms']} ms**, max **{t['max_interval_ms']} ms**",
            f"- Example dumps: {', '.join(f'`{p}`' for p in t['example_dumps'])}",
            f"- Repro exec: `{t['example_exec']}`",
            "",
        ])

    lines.append(f"## Load-Transition Dumps ({len(report['load_transitions'])})")
    if not report["load_transitions"]:
        lines.append("_None detected._")
    for t in report["load_transitions"]:
        lines.append(
            f"- `{t['signature']}`: {t['count']} dumps across {t['runs_affected']} runs "
            f"(median {t['median_interval_ms']} ms, max {t['max_interval_ms']} ms)"
        )

    lines.extend(["", f"## External / Scheduler Jitter — Acknowledged, Do Not Auto-File ({len(report['external_noise'])})"])
    if not report["external_noise"]:
        lines.append("_None detected._")
    for t in report["external_noise"]:
        lines.append(
            f"- `{t['signature']}`: {t['count']} dumps across {t['runs_affected']} runs "
            f"(median {t['median_interval_ms']} ms, max {t['max_interval_ms']} ms)"
        )

    lines.extend(["", f"## One-Off Dumps — Track Only ({len(report['one_offs'])})"])
    if not report["one_offs"]:
        lines.append("_None detected._")
    for t in report["one_offs"][:15]:
        lines.append(
            f"- `{t['signature']}`: {t['count']} dump(s) in run(s) {t['runs']} "
            f"(median {t['median_interval_ms']} ms, max {t['max_interval_ms']} ms)"
        )
    if len(report["one_offs"]) > 15:
        lines.append(f"- ... and {len(report['one_offs']) - 15} more one-off signatures in `summary.json`.")
    lines.append("")
    return "\n".join(lines)


def write_reports(session_dir: Path, events: list[dict], runs_completed: int) -> dict:
    report = cluster_events(events)
    report["runs_completed"] = runs_completed
    (session_dir / "summary.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    (session_dir / "rca-prompt.md").write_text(
        render_rca_prompt(session_dir, report, runs_completed), encoding="utf-8"
    )
    return report


def run_single(
    playwright,
    url_base: str,
    session_dir: Path,
    run_index: int,
    map_name: str,
    seed: int,
    duration_s: int,
    bot_count: int,
    max_per_minute: int,
    cooldown_ms: int,
    width: int,
    height: int,
    browser_name: str,
    timer_pacing: bool,
    events_fh,
) -> tuple[dict, list[dict]]:
    run_dir = session_dir / f"run-{run_index:02d}"
    run_dir.mkdir(parents=True, exist_ok=True)
    exec_cmd = build_exec_commands(map_name, seed, bot_count, width, height)
    params = {
        "harness": "1",
        "telemetry": "1",
        "exec": exec_cmd,
    }
    if not timer_pacing:
        params["timer_pacing"] = "0"
    url = f"{url_base}/raw.html?{urllib.parse.urlencode(params)}"

    run_meta = {
        "run": run_index,
        "map": map_name,
        "seed": seed,
        "bots": bot_count,
        "duration_s": duration_s,
        "width": width,
        "height": height,
        "timer_pacing": timer_pacing,
        "exec": exec_cmd,
        "url": url,
    }

    launcher = getattr(playwright, browser_name)
    if browser_name == "firefox":
        browser = launcher.launch(
            headless=True,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={
                "webgl.force-enabled": True,
                "webgl.disabled": False,
                "gfx.webrender.software": True,
                "layers.acceleration.disabled": True,
                "dom.quotaManager.temporaryStorage.fixedLimit": 4194304,
            },
        )
    else:
        browser = launcher.launch(headless=True)
    context = browser.new_context(viewport={"width": width, "height": height})
    page = context.new_page()
    console_lines: list[str] = []
    page.on("console", lambda msg: console_lines.append(f"[{msg.type}] {msg.text}"))
    page.on("pageerror", lambda err: console_lines.append(f"[pageerror] {err}"))

    dumps: list[dict] = []
    dump_counter = 0

    def drain_bundles() -> None:
        nonlocal dump_counter
        bundles = page.evaluate(
            """() => {
              const api = window.__rawHost?.rageShake;
              if (!api?.takeAutoBundles) return [];
              return api.takeAutoBundles().map((b) => {
                let bin = '';
                const bytes = b.bytes;
                for (let i = 0; i < bytes.length; i += 8192) {
                  bin += String.fromCharCode.apply(null, bytes.subarray(i, i + 8192));
                }
                return { filename: b.filename, b64: btoa(bin) };
              });
            }"""
        )
        for item in bundles:
            dump_counter += 1
            raw = base64.b64decode(item["b64"])
            dump_dir = run_dir / f"dump-{dump_counter:03d}"
            ev = unpack_bundle(raw, dump_dir, run_meta, dump_counter)
            dumps.append(ev)
            events_fh.write(json.dumps(ev, separators=(",", ":")) + "\n")
            events_fh.flush()
            print(
                f"  [run {run_index:02d} dump {dump_counter:03d}] "
                f"{ev['classification']} ({ev['phase_context']}) "
                f"frame={ev['frame']} interval={ev['interval_ms']}ms "
                f"work={ev['work_ms']}ms dom={ev['dominant']}"
            )

    try:
        page.goto(url, wait_until="domcontentloaded", timeout=30000)
        page.wait_for_function("() => !!window.__rawHost?.rageShake", timeout=30000)
        page.evaluate(
            """(cfg) => window.__rawHost.rageShake.setAutoJank(cfg)""",
            {
                "enabled": True,
                "cooldownMs": cooldown_ms,
                "maxPerMinute": max_per_minute,
                "download": False,
            },
        )
        # Enable auto-jank immediately; harness=1 gates stepping until
        # all packs mount.
        deadline = time.monotonic() + duration_s
        while time.monotonic() < deadline:
            time.sleep(1.0)
            drain_bundles()
        # One final drain after the timer expires.
        drain_bundles()
        frames = page.evaluate("() => window.__rawHost?.frames?.() ?? 0")
        run_meta["frames"] = frames
        run_meta["dumps"] = len(dumps)
    finally:
        (run_dir / "console.log").write_text("\n".join(console_lines) + "\n", encoding="utf-8")
        (run_dir / "meta.json").write_text(json.dumps(run_meta, indent=2) + "\n", encoding="utf-8")
        context.close()
        browser.close()

    return run_meta, dumps


def main() -> int:
    parser = argparse.ArgumentParser(description="Repeatable cbot jank-hunt harness.")
    parser.add_argument("--dist", type=Path, default=DEFAULT_DIST, help="Debug dist with cbot (default: dist-debug)")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT, help="Base output directory")
    parser.add_argument("--session", default=None, help="Session folder name (default: timestamp)")
    parser.add_argument("--runs", type=int, default=20, help="Number of bot matches to run")
    parser.add_argument("--duration-s", type=int, default=90, help="Seconds per match")
    parser.add_argument("--maps", default=",".join(DEFAULT_MAPS), help="Comma-separated map rotation")
    parser.add_argument("--base-seed", type=int, default=1337, help="Base seed (incremented per run)")
    parser.add_argument("--bots", type=int, default=4, help="Number of server bots to add (0-4)")
    parser.add_argument("--max-per-minute", type=int, default=3, help="Max auto-dumps per 60s window")
    parser.add_argument("--cooldown-ms", type=int, default=10000, help="Minimum ms between auto-dumps")
    parser.add_argument("--width", type=int, default=800, help="Viewport/render width")
    parser.add_argument("--height", type=int, default=600, help="Viewport/render height")
    parser.add_argument("--browser", default="firefox", choices=["firefox", "chromium"])
    parser.add_argument("--timer-pacing", action="store_true", help="Keep debug worker setTimeout(16) pacing")
    parser.add_argument("--serve", action="store_true", help="Serve dist-debug/ and accept POSTed bundles from your own browser")
    parser.add_argument("--port", type=int, default=8088, help="Port for --serve (default: 8088)")
    parser.add_argument("--analyze", type=Path, default=None, help="Re-cluster an existing session directory")
    args = parser.parse_args()

    if args.analyze is not None:
        session_dir = args.analyze.resolve()
        events_path = session_dir / "events.jsonl"
        if not events_path.is_file():
            raise SystemExit(f"no {events_path}")
        events = [json.loads(line) for line in events_path.read_text(encoding="utf-8").splitlines() if line.strip()]
        runs = len(list(session_dir.glob("run-*")))
        report = write_reports(session_dir, events, runs)
        print(
            f"Analyzed {report['total_dumps']} dumps across {runs} runs: "
            f"{len(report['themes'])} themes, {len(report['load_transitions'])} load-transition, "
            f"{len(report['external_noise'])} external jitter, {len(report['one_offs'])} one-offs."
        )
        print(f"Prompt written to: {session_dir / 'rca-prompt.md'}")
        return 0

    if args.serve:
        require_cbot_debug_dist(args.dist.resolve())
        session_name = args.session or dt.datetime.now().strftime("%Y%m%d-%H%M%S")
        session_dir = (args.out / session_name).resolve()
        session_dir.mkdir(parents=True, exist_ok=True)
        events_path = session_dir / "events.jsonl"
        maps = [m.strip() for m in args.maps.split(",") if m.strip()]
        map_name = maps[0]
        exec_cmd = build_exec_commands(map_name, args.base_seed, args.bots, args.width, args.height)
        params = {
            "harness": "1",
            "telemetry": "1",
            "timer_pacing": "0",
            "auto_jank": "1",
            "max_per_minute": str(args.max_per_minute),
            "cooldown_ms": str(args.cooldown_ms),
            "jank_upload": "/__jank_hunt/bundle",
            "jank_run": "1",
            "jank_map": map_name,
            "jank_seed": str(args.base_seed),
            "exec": exec_cmd,
        }
        state: dict = {"events": [], "dumps": {}}
        lock = threading.Lock()
        handler = make_serve_handler(args.dist.resolve(), session_dir, events_path, lock, state)
        server = ThreadingHTTPServer(("127.0.0.1", args.port), handler)
        cbot_url = f"http://127.0.0.1:{args.port}/raw.html?{urllib.parse.urlencode(params)}"
        manual_params = {k: v for k, v in params.items() if k != "exec"}
        manual_url = f"http://127.0.0.1:{args.port}/raw.html?{urllib.parse.urlencode(manual_params)}"
        print(f"jank-hunt server listening on http://localhost:{args.port}")
        print(f"Session dir: {session_dir}")
        print(f"Live tail:   tail -f {events_path}")
        print(f"\nOpen in your Windows browser:")
        print(f"  cbot match:  {cbot_url}")
        print(f"  manual play: {manual_url}")
        print("\nPress Ctrl+C to stop and write summary.json + rca-prompt.md.")
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            print("\nStopping server...")
        finally:
            server.shutdown()
        report = write_reports(session_dir, state["events"], max(1, len(state["dumps"])))
        print(
            f"Saved {report['total_dumps']} dumps | themes={len(report['themes'])} "
            f"load={len(report['load_transitions'])} external={len(report['external_noise'])} "
            f"one_offs={len(report['one_offs'])}"
        )
        print(f"RCA prompt: {session_dir / 'rca-prompt.md'}")
        return 0

    ensure_display()
    require_cbot_debug_dist(args.dist.resolve())

    session_name = args.session or dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    session_dir = (args.out / session_name).resolve()
    session_dir.mkdir(parents=True, exist_ok=True)
    maps = [m.strip() for m in args.maps.split(",") if m.strip()]

    from playwright.sync_api import sync_playwright

    server, port = start_server(args.dist.resolve())
    url_base = f"http://127.0.0.1:{port}"
    all_events: list[dict] = []
    runs_meta: list[dict] = []

    print(f"jank-hunt session: {session_dir}")
    print(f"Serving {args.dist} at {url_base} ({args.runs} runs x {args.duration_s}s, maps={maps})")

    try:
        with (session_dir / "events.jsonl").open("a", encoding="utf-8") as events_fh, sync_playwright() as pw:
            for i in range(1, args.runs + 1):
                map_name = maps[(i - 1) % len(maps)]
                seed = args.base_seed + (i - 1)
                print(f"[run {i:02d}/{args.runs:02d}] map={map_name} seed={seed} bots={args.bots}")
                meta, dumps = run_single(
                    pw,
                    url_base,
                    session_dir,
                    i,
                    map_name,
                    seed,
                    args.duration_s,
                    args.bots,
                    args.max_per_minute,
                    args.cooldown_ms,
                    args.width,
                    args.height,
                    args.browser,
                    args.timer_pacing,
                    events_fh,
                )
                runs_meta.append(meta)
                all_events.extend(dumps)
                print(f"  done: frames={meta.get('frames', 0)} dumps={len(dumps)}")
    finally:
        server.shutdown()

    report = write_reports(session_dir, all_events, len(runs_meta))
    print(
        f"\nComplete: {report['total_dumps']} dumps across {len(runs_meta)} runs | "
        f"themes={len(report['themes'])} load={len(report['load_transitions'])} "
        f"external={len(report['external_noise'])} one_offs={len(report['one_offs'])}"
    )
    print(f"Query live index: rg <pattern> {session_dir / 'events.jsonl'}")
    print(f"RCA prompt:       {session_dir / 'rca-prompt.md'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
