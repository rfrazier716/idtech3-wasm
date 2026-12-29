"""The shipped build as a player meets it: real time, real
input, a fresh profile, and only what a browser can see from
outside (pixels, the console, page errors, pointer lock)."""

from __future__ import annotations

import functools
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from . import pictures
from .session import Failed

FRAME_MS = 16
# What the browser says when it refuses a lock a click asked for.
REFUSALS = ("denied because the document is not focused",
            "denied because the browser failed to lock")


class Browser:
    def __init__(self, page, out: Path):
        self.page = page
        self.out = out
        self.logs: list[str] = []
        self.errors: list[str] = []
        page.on("console", lambda m: self.logs.append(m.text))
        page.on("pageerror", lambda e: self.errors.append(str(e)[:300]))

    def open(self, url: str):
        self.page.goto(url)
        self.page.bring_to_front()

    def wait(self, frames: int):
        self.page.wait_for_timeout(max(1, frames) * FRAME_MS)
        if self.errors:
            raise Failed(f"page error: {self.errors[0]}")

    def wait_log(self, text: str, timeout_s: float = 90):
        deadline = time.time() + timeout_s
        while not any(text in line for line in self.logs):
            if time.time() > deadline:
                raise Failed(f"no console line {text!r} in {timeout_s} s")
            self.wait(30)

    def box(self) -> dict:
        return self.page.locator("#game").bounding_box()

    def screenshot(self, name: str):
        png = self.page.locator("#game").screenshot()
        (self.out / f"{name}.png").write_bytes(png)
        return pictures.load(png)

    def key(self, key: str, frames: int = 3):
        self.page.keyboard.press(key)
        self.wait(frames)

    def hold(self, key: str, frames: int, after: int = 10):
        self.page.keyboard.down(key)
        self.wait(frames)
        self.page.keyboard.up(key)
        self.wait(after)

    def type(self, text: str, frames: int = 30):
        self.page.keyboard.type(text, delay=20)
        self.wait(frames)

    def click_button(self, frames: int = 30, button: str = "left"):
        self.page.mouse.down(button=button)
        self.wait(2)
        self.page.mouse.up(button=button)
        self.wait(frames)

    def click_canvas(self, frames: int = 60):
        b = self.box()
        mark = len(self.logs)
        self.page.mouse.move(b["x"] + b["width"] / 2,
                             b["y"] + b["height"] / 2)
        self.click_button(frames)
        self.reclaim_lock(mark, frames)

    def pointer_locked(self) -> bool:
        return self.page.evaluate(
            "() => document.pointerLockElement ==="
            " document.getElementById('game')")

    def reclaim_lock(self, mark: int, frames: int, aim=None):
        """Under xvfb Firefox sometimes refuses the lock a click
        asked for. A player presses again; so does the driver,
        only when the browser gave one of those reasons since
        `mark`, with the middle button, after `aim` has put the
        cursor somewhere harmless."""
        for _ in range(2):
            refused = any(r in line for r in REFUSALS
                          for line in self.logs[mark:])
            if not refused or self.pointer_locked():
                return
            if aim:
                aim()
            mark = len(self.logs)
            self.click_button(frames, button="middle")


def serve(directory: Path):
    class Quiet(SimpleHTTPRequestHandler):
        def log_message(self, *_args):
            pass

    server = ThreadingHTTPServer(
        ("127.0.0.1", 0),
        functools.partial(Quiet, directory=str(directory)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def run_shipped(scenario, viewport, out: Path, dist: Path, Run) -> list[dict]:
    from playwright.sync_api import sync_playwright
    import smoke

    width, height, dpr = viewport
    server = serve(dist)
    try:
        with sync_playwright() as p:
            browser = smoke._launch_browser(
                p, type("Args", (), {"browser": "firefox"})())
            context = browser.new_context(
                viewport={"width": width, "height": height},
                device_scale_factor=dpr)
            player = Browser(context.new_page(), out)
            run = Run(player)
            try:
                player.open(f"http://127.0.0.1:{server.server_address[1]}"
                            "/raw.html")
                scenario.run(run)
            except Failed as exc:
                run.check("scenario ran to its end", False, str(exc))
            if player.errors:
                run.check("no page errors", False, player.errors[0])
            (out / "console.log").write_text("\n".join(player.logs))
            context.close()
            browser.close()
            return run.results
    finally:
        server.shutdown()
