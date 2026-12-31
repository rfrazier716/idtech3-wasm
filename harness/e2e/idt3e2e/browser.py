"""The shipped build as a player meets it: real time, real
input, a fresh profile, and only what a browser can see from
outside (pixels, the console, page errors, pointer lock)."""

from __future__ import annotations

import time
from pathlib import Path

from . import pictures
from .engine import launch_browser, serve
from .session import Failed

FRAME_MS = 16
# What the browser says when it refuses a lock a click asked for.
REFUSALS = ("denied because the document is not focused",
            "denied because the browser failed to lock")


class BrowserPage:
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
        """Take the mouse with a click high on the canvas, where a
        menu has its title and nothing to press: the cursor is
        under an unlocked pointer."""
        b = self.box()
        mark = len(self.logs)
        self.page.mouse.move(b["x"] + b["width"] / 2,
                             b["y"] + b["height"] * 0.08)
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


def run_shipped(scenario, viewport, out: Path, dist: Path, run,
                video_dir=None) -> None:
    """One scenario at one viewport against the product build,
    served as it is. With video_dir, Playwright records the page
    to a webm there."""
    from playwright.sync_api import sync_playwright

    width, height, dpr = viewport
    with serve(dist) as url, sync_playwright() as p:
        browser = launch_browser(p)
        options = {"viewport": {"width": width, "height": height},
                   "device_scale_factor": dpr}
        if video_dir is not None:
            Path(video_dir).mkdir(parents=True, exist_ok=True)
            options["record_video_dir"] = str(video_dir)
            options["record_video_size"] = {
                "width": min(width, 1280), "height": min(height, 720)}
        context = browser.new_context(**options)
        player = BrowserPage(context.new_page(), out)
        run.player = player
        try:
            player.open(f"{url}/raw.html")
            scenario.run(run)
        except Failed as exc:
            run.check("scenario ran to its end", False, str(exc))
        if player.errors:
            run.check("no page errors", False, player.errors[0])
        (out / "console.log").write_text("\n".join(player.logs))
        context.close()
        browser.close()
