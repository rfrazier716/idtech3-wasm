#!/usr/bin/env python3
"""Smoke test: boot OpenArena headless, capture an in-engine
screenshot, verify it is not black. Also the shared runner
(run_engine) every deterministic check boots through.

The raw artifact (host_web.wasm + raw.html in dist) is the
product path: the runner serves a temp tree under
harness/out/tmp with the harness pack as baseoa/pak0.pk3
(the full OpenArena set with --full), extra files in an
overlay pack in the last free pak slot (later pack names
search first, so synthetic vm/*.qvm overrides the harness
pack under sv_pure 0), and boots raw.html?harness=1 so
stepping holds until the pack fetches settle and the
overlay is mounted before the UI guest loads or any
startup command runs. Console lines come from
window.__rawHost.logs, screenshots from __rawHost.shots
(bytes as written by the engine, by basename), and
memfs_out files from __rawHost.files (storage writes
captured by path). Page screenshots of a WebGL canvas
without preserveDrawingBuffer come back black, so we
never use them.

A dist without the raw artifact but with ioquake3.html
still boots the legacy Emscripten page (baseline builds
for comparison), with MEMFS injection as before.

By default only the minimal harness pack is loaded
(tools/make-harness-pack.py) instead of the full 366MB
OpenArena set. Pass --full for the complete asset set,
--map to load a map before screenshotting, --timedemo
for demo playback.

Usage: .venv/bin/python harness/smoke.py [--full] [--map aggressor]
Env: CHROME_HEADLESS_SHELL=/path/to/chrome-headless-shell

Browser: Firefox on Mesa llvmpipe by default. Chromium's
SwiftShader Vulkan segfaulted on the Emscripten engine;
Firefox + llvmpipe renders correctly. Firefox needs a
display for llvmpipe WebGL, so with no DISPLAY we re-exec
under xvfb-run when available. --browser chromium keeps
the old path for comparison.
"""
import argparse
import base64
import functools
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import zipfile
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "harness" / "out"
# 0: a free port per run, so deterministic checks can run side by side.
PORT = int(os.environ.get("HARNESS_PORT", "0"))

# The pack set the raw composition fetches through storage,
# in fetch order. Search order is by name within baseoa:
# later names are searched first, so pak6-patch088 wins
# over pak0.
BASEOA_PAKS = [
    "pak0.pk3", "pak1-maps.pk3", "pak2-players-mature.pk3",
    "pak2-players.pk3", "pak4-textures.pk3", "pak5-TA.pk3", "pak6-misc.pk3",
    "pak6-patch085.pk3", "pak6-patch088.pk3",
]


def free_port() -> int:
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def is_raw_dist(dist) -> bool:
    """Raw artifact detection: host_web.wasm + raw.html."""
    dist = Path(dist)
    return (dist / "host_web.wasm").is_file() and \
        (dist / "raw.html").is_file()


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

RAW_STATE_JS = """() => ({
  logs: window.__rawHost?.logs ?? [],
  shots: Object.keys(window.__rawHost?.shots ?? {}),
  frames: window.__rawHost?.frames() ?? 0,
})"""

RAW_FINAL_JS = """() => ({
  logs: window.__rawHost?.logs ?? [],
  shots: window.__rawHost?.shots ?? {},
  files: window.__rawHost?.files ?? {},
})"""

# Legacy page has no __rawHost; count animation frames
# under the same name so a stall script written against
# engine frames keeps its meaning on a baseline dist.
LEGACY_FRAME_COUNTER_JS = """
(() => {
  const origRAF = window.requestAnimationFrame.bind(window);
  let frames = 0;
  window.__rawHost = { frames: () => frames };
  window.requestAnimationFrame = (cb) => origRAF((ts) => {
    frames++;
    cb(ts);
  });
})();
"""


def nonblack_fraction(path: Path) -> float:
    from PIL import Image
    img = Image.open(path).convert("L")
    px = img.tobytes()
    return sum(1 for v in px if v > 16) / len(px)


def _extra_entry_path(src, dst_dir) -> str:
    """Game-relative pack entry for one extra_files triple.

    Old MEMFS shape: (src, dst_dir, local_path) landed at
    dst_dir/basename(src), e.g. ("baseoa/vm/cgame.qvm",
    "/baseoa/vm", ...) at /baseoa/vm/cgame.qvm. The pack
    entry drops the game directory: vm/cgame.qvm.
    """
    name = Path(src).name
    dst = str(dst_dir).strip("/")
    path = f"{dst}/{name}" if dst else name
    if path.startswith("baseoa/"):
        path = path[len("baseoa/"):]
    if not path or ".." in Path(path).parts:
        raise ValueError(f"bad extra file destination: {src!r} {dst_dir!r}")
    return path


def _write_overlay_pack(path: Path, entries: dict) -> None:
    """Deterministic stored pack: fixed timestamps, entry
    order as given (later extra files already won)."""
    with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED) as z:
        for name, data in entries.items():
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_STORED
            info.external_attr = 0o644 << 16
            z.writestr(info, data)


def _merge_pack(base: Path, entries: dict, out: Path) -> None:
    """Copy of pack `base` with `entries` replacing or
    adding same-named entries. Local records of untouched
    entries copy verbatim (compressed bytes included), so
    a full-size pak0 merges without recompression. Only
    used when no free pak slot remains for an overlay.
    """
    replaced = set(entries)
    with zipfile.ZipFile(base) as z:
        infos = [i for i in z.infolist()
                 if i.filename not in replaced
                 and not i.filename.endswith("/")]
    raw = base.read_bytes()
    body = bytearray()
    central = []
    for info in infos:
        offset = len(body)
        start = info.header_offset
        if raw[start:start + 4] != b"PK\x03\x04":
            raise ValueError(f"{base}: bad local header for {info.filename}")
        name_len, extra_len = struct.unpack_from("<HH", raw, start + 26)
        data_start = start + 30 + name_len + extra_len
        record = bytearray(raw[start:data_start + info.compress_size])
        # The local header may carry zero sizes with a data
        # descriptor behind the data; the central directory
        # values below are authoritative either way.
        struct.pack_into("<III", record, 14, info.CRC,
                         info.compress_size, info.file_size)
        body += record
        central.append((info, offset))
    for name, data in entries.items():
        info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_STORED
        info.external_attr = 0o644 << 16
        info.CRC = zipfile.crc32(data)
        info.compress_size = info.file_size = len(data)
        offset = len(body)
        encoded = name.encode()
        body += struct.pack(
            "<IHHHHHIIIHH", 0x04034B50, 20, 0, zipfile.ZIP_STORED,
            0, 0x21, info.CRC, len(data), len(data), len(encoded), 0)
        body += encoded + data
        central.append((info, offset))
    cd_start = len(body)
    for info, offset in central:
        encoded = info.filename.encode()
        dos_time = (info.date_time[3] << 11) | (info.date_time[4] << 5) \
            | (info.date_time[5] // 2)
        dos_date = ((info.date_time[0] - 1980) << 9) \
            | (info.date_time[1] << 5) | info.date_time[2]
        body += struct.pack(
            "<IHHHHHHIIIHHHHHII", 0x02014B50, 20, 20, 0,
            info.compress_type, dos_time, dos_date, info.CRC,
            info.compress_size, info.file_size, len(encoded),
            0, 0, 0, 0, info.external_attr, offset)
        body += encoded
    body += struct.pack(
        "<IHHHHIIH", 0x06054B50, 0, 0, len(central), len(central),
        len(body) - cd_start, cd_start, 0)
    out.write_bytes(bytes(body))


def _build_serve_dir(dist: Path, full: bool, extra_files,
                     serve: Path) -> None:
    """Temp tree the raw page boots from.

    raw.html, host.js, the engine worker scripts and host_web.wasm symlink from dist. The
    harness pack serves as baseoa/pak0.pk3 unless full,
    when the dist pack set serves under its own names.
    Extra .pk3 files take free pak slots and loose extra
    files one overlay pack; the loose overlay gets the
    last free slot and extra packs the slots below it in
    reverse order, so search order matches the old MEMFS
    shape (loose over packs, later extra over earlier,
    everything over pak0). With no free slot (full set
    plus extras) the extras merge into a pak0 copy.
    """
    serve.mkdir(parents=True, exist_ok=True)
    (serve / "baseoa").mkdir(exist_ok=True)
    for name in ("raw.html", "host.js", "host_web.wasm", "engine-client.js", "engine-worker-core.js", "engine-worker.js", "jank.js", "capture.js"):
        (serve / name).symlink_to((dist / name).resolve())
    occupied = {}
    if full:
        for name in BASEOA_PAKS:
            if (dist / "baseoa" / name).is_file():
                occupied[name] = (dist / "baseoa" / name).resolve()
    else:
        harness = dist / "baseoa" / "harness.pk3"
        if not harness.is_file():
            raise FileNotFoundError(
                f"no harness pack in {dist}; run "
                "./tools/fetch-assets.sh && "
                "./tools/make-harness-pack.py, or pass full")
        occupied["pak0.pk3"] = harness.resolve()

    loose: dict[str, bytes] = {}
    packs: list[Path] = []
    merged: dict[str, bytes] = {}
    for src, dst_dir, local in (extra_files or []):
        local = Path(local)
        if Path(src).name.lower().endswith(".pk3") \
                and str(dst_dir).strip("/") in ("", "baseoa"):
            packs.append(local)
            with zipfile.ZipFile(local) as z:
                for name in z.namelist():
                    if not name.endswith("/"):
                        merged[name] = z.read(name)
        else:
            entry = _extra_entry_path(src, dst_dir)
            loose[entry] = local.read_bytes()
            merged[entry] = loose[entry]

    free = [name for name in BASEOA_PAKS if name not in occupied]
    needed = len(packs) + (1 if loose else 0)
    if needed and needed > len(free):
        if "pak0.pk3" not in occupied:
            raise FileNotFoundError(
                f"no pak0.pk3 in {dist} to merge extra files into")
        _merge_pack(occupied["pak0.pk3"], merged,
                    serve / "baseoa" / "pak0.pk3")
        del occupied["pak0.pk3"]
        packs, loose = [], {}
    for name, target in occupied.items():
        (serve / "baseoa" / name).symlink_to(target)
    # Highest free slot first: loose overlay, then extra
    # packs from last to first.
    slots = iter(reversed(free))
    if loose:
        _write_overlay_pack(serve / "baseoa" / next(slots), loose)
    for pack in reversed(packs):
        (serve / "baseoa" / next(slots)).symlink_to(pack.resolve())


def _viewport_for(args, cmds) -> dict:
    """Canvas size: explicit args.viewport, else the
    r_customwidth/r_customheight the startup commands ask
    for (the raw canvas drives the render size), else
    800x600 as before."""
    viewport = getattr(args, "viewport", None)
    if viewport:
        return {"width": viewport[0], "height": viewport[1]}
    width = height = None
    for cmd in cmds:
        m = re.search(r"r_customwidth\s+(\d+)", cmd)
        if m:
            width = int(m.group(1))
        m = re.search(r"r_customheight\s+(\d+)", cmd)
        if m:
            height = int(m.group(1))
    return {"width": width or 800, "height": height or 600}


def _launch_browser(p, args):
    if args.browser == "firefox":
        return p.firefox.launch(
            headless=False,
            env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
            firefox_user_prefs={
                "webgl.force-enabled": True,
                "webgl.disabled": False,
                "gfx.webrender.software": True,
                "layers.acceleration.disabled": True,
                "dom.quotaManager.temporaryStorage.fixedLimit": 4194304})
    return p.chromium.launch(
        executable_path=os.environ.get("CHROME_HEADLESS_SHELL"),
        args=["--use-gl=angle", "--use-angle=swiftshader",
              "--enable-unsafe-swiftshader", "--no-sandbox",
              "--autoplay-policy=no-user-gesture-required",
              "--disable-gpu-watchdog",
              "--gpu-watchdog-timeout-seconds=120"])


def _fill_memfs_out(memfs_out, files: dict) -> None:
    """memfs_out keys are absolute engine paths
    (/match.jsonl); captured storage paths may spell the
    same file without the leading slash or under baseoa/.
    Missing files leave the caller's placeholder, as the
    MEMFS read did."""
    if not memfs_out:
        return
    by_norm = {}
    for path, b64 in files.items():
        norm = path.strip("/")
        by_norm[norm] = b64
        if norm.startswith("baseoa/"):
            by_norm.setdefault(norm[len("baseoa/"):], b64)
    for requested in list(memfs_out):
        norm = str(requested).strip("/")
        candidates = [norm, Path(norm).name]
        if norm.startswith("baseoa/"):
            candidates.append(norm[len("baseoa/"):])
        for candidate in candidates:
            if candidate in by_norm:
                memfs_out[requested] = base64.b64decode(by_norm[candidate])
                break


class ManualPage:
    """Driver for the debug page's manual stepping
    (?step=manual, web/raw-debug.html). Frames run only when
    the driver steps; real DOM input dispatched between steps
    lands in exactly the next frame, stamped with the page's
    synthetic clock, so a driven run repeats exactly."""

    def __init__(self, page, console):
        self.page = page
        self.console = console
        self._seen = 0

    def _pull_logs(self):
        logs = self.page.evaluate(
            "n => window.__rawHost.logs.slice(n)", self._seen)
        self.console.extend(logs)
        self._seen += len(logs)

    def step(self, n=1):
        """Run n frames; returns the probe after them."""
        probe = self.page.evaluate("n => window.__rawHost.step(n)", n)
        self._pull_logs()
        return probe

    def probe(self):
        return self.page.evaluate("() => window.__rawHost.probe()")

    def exec(self, line):
        """Queue a console line for the next step."""
        self.page.evaluate("l => window.__rawHost.exec(l)", line)

    def press(self, key):
        """Real keydown and keyup on the game canvas
        (Playwright key name, e.g. ArrowDown, Enter)."""
        self.page.locator("#game").focus()
        self.page.keyboard.press(key)

    def mouse_to(self, x, y):
        """Real mouse move to canvas pixel (x, y)."""
        box = self.page.locator("#game").bounding_box()
        self.page.mouse.move(box["x"] + x, box["y"] + y)

    def step_until(self, done, limit, chunk=1):
        """Step until done(probe, console) holds; returns the
        probe. Raises after `limit` frames: a driven run that
        never reaches its condition is a failure, not a
        timeout to wait out."""
        ran = 0
        probe = self.probe()
        while not done(probe, self.console):
            if ran >= limit:
                raise RuntimeError(
                    f"condition not reached after {ran} frames; "
                    f"probe {probe}")
            probe = self.step(chunk)
            ran += chunk
        return probe


def _run_engine_raw(args, cmds, dist, stop_when=None, extra_files=None,
                    memfs_out=None, drive=None):
    """Boot the raw artifact. Startup commands keep their
    exact order and spelling, joined for ?exec= and queued
    before the first frame; ?harness=1 holds stepping
    until the pack set settles (see web/raw.html). With
    drive, the page boots in manual stepping and
    drive(ManualPage) runs the whole session; stop_when and
    the wall-clock poll do not apply."""
    tmp_root = OUT / "tmp"
    tmp_root.mkdir(parents=True, exist_ok=True)
    serve = Path(tempfile.mkdtemp(prefix="raw-serve-", dir=tmp_root))
    server = None
    try:
        _build_serve_dir(dist, args.full, extra_files, serve)

        class QuietHandler(SimpleHTTPRequestHandler):
            def log_message(self, _fmt, *_args):
                pass

        handler = functools.partial(QuietHandler, directory=str(serve))
        server = ThreadingHTTPServer(("127.0.0.1", PORT), handler)
        port = server.server_address[1]
        threading.Thread(target=server.serve_forever, daemon=True).start()

        console: list[str] = []
        shot_names: list[str] = []
        shot_bytes: dict[str, bytes] = {}
        fatal = getattr(args, "fatal_markers", ("ERROR:", "CONTEXT_LOST"))
        poll_ms = getattr(args, "poll_ms", 1000)
        exec_line = ";".join(cmds)
        url = f"http://127.0.0.1:{port}/raw.html?harness=1"
        if drive is not None:
            url += "&step=manual"
        if exec_line:
            url += "&exec=" + urllib.parse.quote(exec_line, safe="")
        with sync_playwright() as p:
            browser = _launch_browser(p, args)
            # context_options: what a driver needs of the page's
            # context, such as video recording.
            page = browser.new_page(viewport=_viewport_for(args, cmds),
                                    **getattr(args, "context_options", {}))
            stall = getattr(args, "stall_script", None)
            if stall:
                page.add_init_script(stall)
            page.on("pageerror",
                    lambda e: console.append(f"PAGEERROR: {e}"))
            page.goto(url)
            seen_logs = 0
            deadline = time.time() + args.timeout
            if drive is not None:
                page.set_default_timeout(args.timeout * 1000)
                page.wait_for_function(
                    "() => window.__rawHost?.manual === true")
                page.evaluate("() => window.__rawHost.booted()")
                manual = ManualPage(page, console)
                manual._pull_logs()
                try:
                    drive(manual)
                except Exception as exc:  # reported, not raised
                    console.append(f"DRIVE FAILED: {exc}")
                seen_logs = manual._seen
                deadline = 0
            while time.time() < deadline:
                page.wait_for_timeout(poll_ms)
                try:
                    state = page.evaluate(RAW_STATE_JS)
                except Exception:
                    state = None
                if state is not None:
                    logs = state["logs"]
                    console.extend(logs[seen_logs:])
                    seen_logs = len(logs)
                    shot_names = state["shots"]
                if stop_when is not None:
                    if stop_when(console, shot_names):
                        break
                elif shot_names:
                    break
                if any(marker in line for line in console
                       for marker in fatal):
                    break
            # One settle drain: a file write issued in the
            # frame after its DONE marker still lands in
            # __rawHost.files before we read it back.
            try:
                page.wait_for_timeout(250)
                final = page.evaluate(RAW_FINAL_JS)
                console.extend(final["logs"][seen_logs:])
                shot_bytes = {
                    Path(name).name: base64.b64decode(data)
                    for name, data in final["shots"].items()}
                _fill_memfs_out(memfs_out, final["files"])
            except Exception:
                pass
            page.context.close()  # finishes a video
            browser.close()
        return console, shot_bytes
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
        shutil.rmtree(serve, ignore_errors=True)


def run_engine(args, cmds, dist, stop_when=None, extra_files=None,
               memfs_out=None, drive=None):
    """Boot engine in browser host, return (console_lines,
    {shot_name: bytes}). stop_when(console, shot_names)
    -> bool ends polling early. extra_files entries are
    (src, dst_dir, local_path); memfs_out maps absolute
    engine paths to bytes, filled in place.

    Optional args attributes beyond browser/full/timeout:
    stall_script (init script, virtual-clock), fatal_
    markers (console substrings that end polling; default
    ERROR:/CONTEXT_LOST), poll_ms, viewport.

    drive(ManualPage) runs a manually stepped session with
    real browser input instead (debug build only).
    """
    dist = Path(dist)
    if is_raw_dist(dist):
        return _run_engine_raw(args, cmds, dist, stop_when,
                               extra_files, memfs_out, drive)
    if drive is not None:
        raise ValueError("drive needs the raw debug build")
    if (dist / "ioquake3.html").is_file():
        return _run_engine_legacy(args, cmds, dist, stop_when,
                                  extra_files, memfs_out)
    raise FileNotFoundError(
        f"no raw artifact (host_web.wasm + raw.html) or legacy "
        f"build (ioquake3.html) in {dist}; run ./tools/build.sh first")


def _run_engine_legacy(args, cmds, dist, stop_when=None, extra_files=None,
               memfs_out=None):
    """Legacy Emscripten page, for baseline dists only."""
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
            browser = _launch_browser(p, args)
            page = browser.new_page(viewport=_viewport_for(args, cmds))
            stall = getattr(args, "stall_script", None)
            if stall:
                page.add_init_script(LEGACY_FRAME_COUNTER_JS)
                page.add_init_script(stall)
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
                page.wait_for_timeout(getattr(args, "poll_ms", 1000))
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
                fatal = getattr(args, "fatal_markers",
                                ("ERROR:", "CONTEXT_LOST"))
                if any(marker in line for line in console
                       for marker in fatal):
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


# Menu session for --manual-stepping: (input, frames after).
# Mouse targets are canvas pixels; keys are Playwright names.
MANUAL_SESSION = [
    (("mouse", 400, 300), 2), (("mouse", 420, 330), 2),
    (("key", "ArrowDown"), 3), (("key", "ArrowDown"), 3),
    (("mouse", 200, 150), 2), (("key", "Enter"), 5),
    (("key", "Escape"), 5), (("mouse", 600, 450), 2),
]


def manual_stepping(args, cmds, dist) -> int:
    """Manual stepping self-check (debug build). Same seed,
    clock and input on the same frames, run twice, must give
    identical probes after every step. A third run with the
    last mouse target moved 10 pixels must give a different
    final probe on the same step count, so the comparison
    sees real input and is not vacuous."""
    cmds = cmds + ["+set fixedtime 50", f"+set harness_seed {args.seed}"]

    def session(events=MANUAL_SESSION):
        trace = []

        def drive(page):
            trace.append(page.step_until(lambda p, _c: p["menu"], limit=600))
            trace.append(page.step(5))
            for event, frames in events:
                if event[0] == "mouse":
                    page.mouse_to(event[1], event[2])
                else:
                    page.press(event[1])
                trace.append(page.step(frames))

        console, _ = run_engine(args, cmds, dist, drive=drive)
        failed = [l for l in console if l.startswith("DRIVE FAILED")]
        return trace, failed

    runs = []
    for run in (1, 2):
        trace, failed = session()
        (OUT / f"manual-probes-run{run}.json").write_text(
            json.dumps(trace, indent=1))
        if failed:
            print(f"run{run}: {failed[0]}")
            print("MANUAL STEPPING: FAIL")
            return 1
        print(f"run{run}: {len(trace)} probes, final {json.dumps(trace[-1])}")
        runs.append(trace)
    # heap_bytes is the wasm allocator high-water mark; pack
    # fetch timing interleaves with stepping, so growth timing
    # legitimately differs between runs (#168). Game state,
    # io counters, and every other probe field must match
    # exactly; heap is bounded by the resource checks instead.
    def normalized(trace):
        return [{k: v for k, v in probe.items()
                 if k != "heap_bytes"} for probe in trace]
    ok = (len(runs[0]) == len(MANUAL_SESSION) + 2
          and normalized(runs[0]) == normalized(runs[1]))
    diffs = [i for i, (a, b) in enumerate(
        zip(normalized(runs[0]), normalized(runs[1]))) if a != b]
    print(f"probe diff: {len(diffs)} steps differ"
          + (f" (first {diffs[0]}: {runs[0][diffs[0]]} vs "
             f"{runs[1][diffs[0]]})" if diffs else ""))
    cursors = {json.dumps(p.get("cursor")) for p in runs[0]}
    if len(cursors) < 2:
        print("ERROR: the UI cursor never moved under real mouse input")
        ok = False
    moved = list(MANUAL_SESSION)
    (_, x, y), frames = moved[-1]
    moved[-1] = (("mouse", x + 10, y), frames)
    other, failed = session(moved)
    differs = (len(other) == len(runs[0])
               and other[-1]["steps"] == runs[0][-1]["steps"]
               and other[-1]["cursor"] != runs[0][-1]["cursor"])
    print(f"negative control (last mouse target +10px): final cursor "
          f"{other[-1].get('cursor') if other else None} vs "
          f"{runs[0][-1]['cursor']}: {'differs' if differs else 'SAME'}")
    if failed or not differs:
        ok = False
    print("MANUAL STEPPING:", "pass" if ok else "FAIL")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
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
    ap.add_argument("--manual-stepping", action="store_true",
                    help="debug build: drive the menu with real input under "
                         "manual stepping twice, diff the probes, plus a "
                         "shifted-input negative control")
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
    if not is_raw_dist(dist) and not (dist / "ioquake3.html").exists():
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

    if args.manual_stepping:
        return manual_stepping(args, cmds, dist)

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
    # Legacy line, or the raw composition's menu leg: the
    # gate loads the UI guest before startup commands run,
    # so the menu line precedes map/demo legs too.
    booted = "Common Initialization Complete" in text \
        or "main menu active" in text
    print("booted:", booted)
    for line in console:
        if "ERROR" in line or "Wrote screenshots" in line \
                or "raw exec: screenshot" in line:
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
