"""Booting the engine's browser builds.

A raw build is a directory with raw.html, host.js, host_web.wasm
and <base>/ packs. The debug build also has window.__rawHost, for
manual stepping and reading back files and screenshots."""

from __future__ import annotations

import base64
import functools
import os
import shutil
import tempfile
import threading
import time
import urllib.parse
import zipfile
from contextlib import contextmanager
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SHELL = ("raw.html", "host.js", "host_web.wasm", "engine-client.js",
         "engine-worker-core.js", "engine-worker.js", "jank.js", "capture.js")
FINAL_JS = """() => ({logs: window.__rawHost?.logs ?? [],
                      shots: window.__rawHost?.shots ?? {}})"""


def is_raw(dist) -> bool:
    dist = Path(dist)
    return all((dist / name).is_file() for name in ("raw.html",
                                                    "host_web.wasm"))


def launch_browser(playwright):
    """Firefox with software GL; needs a display (see cli)."""
    return playwright.firefox.launch(
        headless=False,
        env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
        firefox_user_prefs={
            "webgl.force-enabled": True,
            "webgl.disabled": False,
            "gfx.webrender.software": True,
            "layers.acceleration.disabled": True})


@contextmanager
def serve(directory: Path):
    """Serve a directory; yields the base URL."""
    class Quiet(SimpleHTTPRequestHandler):
        def log_message(self, *_args):
            pass

    server = ThreadingHTTPServer(
        ("127.0.0.1", 0),
        functools.partial(Quiet, directory=str(directory)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{server.server_address[1]}"
    finally:
        server.shutdown()
        server.server_close()


class ManualPage:
    """The debug page under manual stepping: frames run only when
    the driver steps, and real input dispatched between steps lands
    in exactly the next frame, so a driven run repeats."""

    def __init__(self, page, console: list):
        self.page = page
        self.console = console
        self._seen = 0

    def pull_logs(self):
        logs = self.page.evaluate(
            "n => window.__rawHost.logs.slice(n)", self._seen)
        self.console.extend(logs)
        self._seen += len(logs)

    def step(self, n=1):
        probe = self.page.evaluate("n => window.__rawHost.step(n)", n)
        self.pull_logs()
        return probe

    def probe(self):
        return self.page.evaluate("() => window.__rawHost.probe()")

    def exec(self, line):
        """Queue a console line for the next step."""
        self.page.evaluate("l => window.__rawHost.exec(l)", line)

    def press(self, key):
        self.page.locator("#game").focus()
        self.page.keyboard.press(key)

    def step_until(self, done, limit: int):
        probe = self.probe()
        for _ in range(limit):
            if done(probe):
                return probe
            probe = self.step(1)
        raise RuntimeError(f"condition not reached in {limit} frames; "
                           f"probe {probe}")


def _serve_dir(dist: Path, pack_set, extra, into: Path):
    """The tree the page boots from. pack_set is the base packs as
    (served name, file); extra is further (name, file): pk3s take
    free pack slots and loose files share one, later over earlier.
    The page only asks for the slot names it knows."""
    base_dir, slots, occupied = pack_set
    (into / base_dir).mkdir(parents=True)
    for name in SHELL:
        (into / name).symlink_to((dist / name).resolve())
    loose = {name: file for name, file in extra
             if not name.endswith(".pk3")}
    packs = [file for name, file in extra if name.endswith(".pk3")]
    free = [name for name in slots if name not in occupied]
    needed = len(packs) + bool(loose)
    occupied = dict(occupied)
    if needed > len(free):
        # No slots left: fold everything into the first pack.
        first = slots[0]
        merged = into / base_dir / first
        shutil.copyfile(occupied.pop(first), merged)
        with zipfile.ZipFile(merged, "a") as out:
            for file in packs:
                with zipfile.ZipFile(file) as z:
                    for entry in z.namelist():
                        out.writestr(entry, z.read(entry))
            for name, file in loose.items():
                out.write(file, name)
        packs, loose, free = [], {}, []
    for name, file in occupied.items():
        (into / base_dir / name).symlink_to(Path(file).resolve())
    if loose:
        with zipfile.ZipFile(into / base_dir / free.pop(), "w") as z:
            for name, file in loose.items():
                z.write(file, name)
    for file in reversed(packs):
        (into / base_dir / free.pop()).symlink_to(Path(file).resolve())


def pack_set(data: dict, dist: Path, full: bool):
    """The game's packs in a build: all of them, or its small
    test pack in the first slot."""
    base_dir, slots = data["base_dir"], data["packs"]
    if full:
        found = {n: dist / base_dir / n for n in slots
                 if (dist / base_dir / n).is_file()}
    else:
        small = dist / base_dir / data["small_pack"]
        if not small.is_file():
            raise FileNotFoundError(f"no {small}")
        found = {slots[0]: small}
    return base_dir, slots, found


def run(dist, data: dict, startup, *, extra=(), full=False, viewport,
        drive=None, stop_when=None, timeout: int = 600,
        video_dir=None):
    """Boot a raw debug build. With drive(ManualPage), frames run
    only as it steps them; otherwise the page runs until
    stop_when(screenshot names). Returns (console, screenshots).
    With video_dir, Playwright records the page to a webm there."""
    from playwright.sync_api import sync_playwright

    dist = Path(dist)
    console: list[str] = []
    shots: dict[str, bytes] = {}
    query = {"harness": "1", "exec": ";".join(startup)}
    if drive is not None:
        query["step"] = "manual"
    with tempfile.TemporaryDirectory(prefix="idt3-e2e-") as work:
        tree = Path(work) / "serve"
        _serve_dir(dist, pack_set(data, dist, full), extra, tree)
        with serve(tree) as url, sync_playwright() as p:
            browser = launch_browser(p)
            options = {"viewport": viewport}
            if video_dir is not None:
                Path(video_dir).mkdir(parents=True, exist_ok=True)
                options["record_video_dir"] = str(video_dir)
                options["record_video_size"] = viewport
            context = browser.new_context(**options)
            page = context.new_page()
            page.on("pageerror",
                    lambda e: console.append(f"PAGEERROR: {e}"))
            page.set_default_timeout(timeout * 1000)
            page.goto(f"{url}/raw.html?"
                      + urllib.parse.urlencode(query,
                                               quote_via=urllib.parse.quote))
            if drive is not None:
                page.wait_for_function(
                    "() => window.__rawHost?.manual === true")
                page.evaluate("() => window.__rawHost.booted()")
                manual = ManualPage(page, console)
                manual.pull_logs()
                try:
                    drive(manual)
                except Exception as exc:  # reported, not raised
                    console.append(f"DRIVE FAILED: {exc}")
            else:
                deadline = time.time() + timeout
                while time.time() < deadline:
                    page.wait_for_timeout(1000)
                    state = page.evaluate(FINAL_JS)
                    if stop_when(list(state["shots"])) or any(
                            "CONTEXT_LOST" in line for line in state["logs"]):
                        break
                page.wait_for_timeout(250)
            final = page.evaluate(FINAL_JS)
            if drive is None:
                console.extend(final["logs"])
            shots = {Path(n).name: base64.b64decode(d)
                     for n, d in final["shots"].items()}
            context.close()  # finishes the video
            browser.close()
    return console, shots
