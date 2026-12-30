"""Driving one player through a scenario on the debug build.

Input is real keyboard events. The probe is read to steer (walk
until there); verdicts come from the recorded demo."""

from __future__ import annotations

import base64
import math
from contextlib import contextmanager
from pathlib import Path

from . import demo


class Failed(Exception):
    """The scenario cannot go on."""


class Player:
    def __init__(self, manual, out: Path, keys: dict, dumper: Path):
        self.manual = manual
        self.keys = keys
        self.dumper = dumper
        self.page = manual.page
        self.out = out
        self.marks: dict[str, int] = {}
        self._takes = 0

    # Live state, for steering only.
    def live(self) -> dict:
        return self.manual.probe()

    def position(self) -> tuple:
        return tuple(self.live()["player"]["origin"])

    def wait(self, frames: int):
        self.manual.step(frames)

    def wait_until(self, done, limit: int = 600):
        for _ in range(limit):
            if done():
                return
            self.manual.step(1)
        raise Failed(f"condition not reached in {limit} frames; {self.live()}")

    def hold(self, *keys: str, frames: int | None = None, until=None,
             limit: int = 600):
        """Hold real keys for `frames`, or until `until()`."""
        self.page.locator("#game").focus()
        for key in keys:
            self.page.keyboard.down(key)
        try:
            if until is None:
                self.wait(frames or 1)
            else:
                self.wait_until(until, limit)
        finally:
            for key in keys:
                self.page.keyboard.up(key)
            self.wait(1)

    def walk_to(self, x: float, y: float, tolerance: float = 16,
                attempts: int = 60):
        """Walk to a spot of an unobstructed floor, keeping the
        view where it is: hold the key for the larger error,
        let go early for the friction, and tap the rest."""
        for _ in range(attempts):
            live = self.live()["player"]
            dx, dy = x - live["origin"][0], y - live["origin"][1]
            if abs(dx) <= tolerance and abs(dy) <= tolerance:
                return
            yaw = math.radians(live["angles"][1])
            ahead = dx * math.cos(yaw) + dy * math.sin(yaw)
            right = dx * math.sin(yaw) - dy * math.cos(yaw)
            if abs(ahead) >= abs(right):
                error, key = ahead, "forward" if ahead > 0 else "back"
            else:
                error, key = right, "right" if right > 0 else "left"
            start = self.position()
            span = abs(error)
            if span > 80:
                self.hold(self.keys[key], until=lambda: math.dist(
                    start[:2], self.position()[:2]) >= span - 50)
            else:
                self.hold(self.keys[key], frames=1)
            self.wait(8)  # come to rest
        raise Failed(f"never reached {x},{y}; at {self.position()}")

    def screenshot(self, name: str) -> bytes:
        png = self.page.locator("#game").screenshot()
        (self.out / f"{name}.png").write_bytes(png)
        return png

    def console(self, line: str, frames: int = 1):
        """A console command through the debug hook (the console
        cannot be typed into yet, #130)."""
        self.manual.exec(line)
        self.wait(frames)

    def mark(self, name: str):
        """Name this moment, to slice the timeline by later."""
        self.marks[name] = self.live()["snap"]["time"]

    @contextmanager
    def recording(self):
        """Record a demo around the block; `take.timeline` is
        readable after it."""
        self._takes += 1
        name = f"e2e{self._takes}"
        take = Take()
        self.console(f"record {name}", 10)
        yield take
        self.console("stoprecord", 10)
        files = self.page.evaluate("() => window.__rawHost.files")
        found = [p for p in files if p.startswith(f"demos/{name}.dm_")]
        if not found:
            raise Failed(f"no demo {name} was written; files: {list(files)}")
        take.path = self.out / Path(found[0]).name
        take.path.write_bytes(base64.b64decode(files[found[0]]))
        take.timeline = demo.decode(take.path, self.dumper)


class Take:
    path: Path
    timeline: demo.Timeline
