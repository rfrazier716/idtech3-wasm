#!/usr/bin/env python3
"""End-to-end player journeys in a real browser.

A journey is a JSON scenario (harness/e2e/scenarios/*.json) of
steps a player takes: boot, grab the mouse, click through the
menu, load a map. Input is real Playwright mouse and keyboard
events only, never console injection through test hooks.

Tiers:
  shipped     the product build (dist/) as a player gets it:
              real time, no hooks, full pack set, a fresh
              browser profile. Checks only what a browser sees
              from outside: canvas pixels, the console, page
              errors, pointer lock and the canvas cursor style.
  repeatable  the debug build (dist-debug/) under manual
              stepping: the same journey on fixed frames, with
              probe assertions (cursor as drawn, menu, session
              state, heap).

Every check reports pass or fail and the journey goes on, so
one run shows every broken phase. A page error or a wait that
times out ends it: later steps report "skipped".

Usage:
  journey.py                      # shipped tier, all viewports
  journey.py --viewport 800x600@1
  journey.py --tier repeatable
Exit 0 when every check passes, 1 otherwise.
"""

from __future__ import annotations

import argparse
import functools
import io
import json
import math
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT / "harness"))
import smoke  # noqa: E402
from hud import Hud  # noqa: E402

SCENARIOS = HERE / "scenarios"
# One file per core player journey; parts/ holds opening steps
# they share.
JOURNEYS = HERE / "journeys"
OUT = ROOT / "harness" / "out" / "e2e"
VIEWPORTS = ["800x600@1", "1600x900@1", "1280x720@2"]
IMAGE_MISS = re.compile(r"R_FindImageFile could not find '([^']+)'")


class Fatal(Exception):
    """The journey cannot go on (page error, wait timed out)."""


def parse_viewport(text: str) -> tuple[int, int, float]:
    m = re.fullmatch(r"(\d+)x(\d+)(?:@([\d.]+))?", text)
    if not m:
        raise argparse.ArgumentTypeError(f"bad viewport {text!r}")
    return int(m.group(1)), int(m.group(2)), float(m.group(3) or 1)


def ui_to_canvas(ux: float, uy: float, w: float, h: float):
    """q3_ui 640x480 virtual point to canvas CSS pixels
    (ui_atoms.c UI_Init: wide screens scale by height and
    centre with a bias)."""
    if w * 480 > h * 640:
        scale = h / 480
        bias = 0.5 * (w - h * 640 / 480)
    else:
        scale, bias = w / 640, 0.0
    return ux * scale + bias, uy * scale


# The menu point a player clicks to take the mouse: the title
# band, clear of every item (idt3-e2e's BrowserPage.click_canvas
# aims at the same height).
GRAB_AT = (320, 38)


class Pixels:
    """Canvas screenshot statistics (Pillow)."""

    def __init__(self, png: bytes):
        from PIL import Image
        self.image = Image.open(io.BytesIO(png)).convert("RGB")
        self.data = list(self.image.get_flattened_data()) if hasattr(self.image, "get_flattened_data") else list(self.image.getdata())

    def fraction(self, test) -> float:
        return sum(1 for px in self.data if test(px)) / len(self.data)

    def white(self) -> float:
        return self.fraction(lambda p: min(p) > 230)

    def lit(self) -> float:
        return self.fraction(lambda p: max(p) > 24)

    def changed(self, other: "Pixels") -> float:
        if self.image.size != other.image.size:
            return 1.0
        return sum(1 for a, b in zip(self.data, other.data)
                   if max(abs(x - y) for x, y in zip(a, b)) > 24) \
            / len(self.data)

    def menu_area(self, region) -> "Pixels":
        """The part of the screenshot a rectangle of the 640x480
        menu covers."""
        (x0, y0), (x1, y1) = region
        w, h = self.image.size
        box = (*ui_to_canvas(x0, y0, w, h), *ui_to_canvas(x1, y1, w, h))
        part = Pixels.__new__(Pixels)
        part.image = self.image.crop(tuple(int(v) for v in box))
        part.data = list(part.image.getdata())
        return part


def left_turn_degrees(before, after) -> tuple[int, float]:
    """How far the view turned left between two pictures of a
    standing player, and how well that angle explains them
    (correlation, 1 is exact). A pure yaw moves every pixel by
    a known perspective mapping, so each whole angle is tried.
    Only the band above the weapon and HUD is compared. The
    focal length is half the width (cg_fov 90), or two thirds
    of the height where a wide screen keeps the vertical view."""
    w = 200
    h = round(w * before.height / before.width)
    old = before.convert("L").resize((w, h)).tobytes()
    new = after.convert("L").resize((w, h)).tobytes()
    cx, cy = (w - 1) / 2, (h - 1) / 2
    best = (0, -1.0)
    for f in {w / 2, max(w / 2, h * 2 / 3)}:
        for deg in range(0, 76):
            sin, cos = math.sin(math.radians(deg)), math.cos(math.radians(deg))
            columns = []
            for x in range(w):
                u = x - cx
                ahead = u * sin + f * cos
                if ahead > 0:
                    ox = f * (u * cos - f * sin) / ahead + cx
                    if -0.5 < ox < w - 0.5:
                        columns.append((x, round(ox), f / ahead))
            pairs = [(new[y * w + x], old[round((y - cy) * k + cy) * w + ox])
                     for x, ox, k in columns
                     for y in range(int(h * 0.15), int(h * 0.55))
                     if -0.5 < (y - cy) * k + cy < h - 0.5]
            if len(pairs) < w * h * 0.08:
                continue
            a, b = zip(*pairs)
            ma, mb = sum(a) / len(a), sum(b) / len(b)
            cov = sum((p - ma) * (q - mb) for p, q in pairs)
            var = sum((p - ma) ** 2 for p in a) * sum((q - mb) ** 2 for q in b)
            match = cov / math.sqrt(var) if var else 0.0
            if match > best[1]:
                best = (deg, match)
    return best


class Journey:
    def __init__(self, page, out: Path, scenario: dict, manual=None):
        self.page = page
        self.out = out
        self.scenario = scenario
        self.manual = manual
        self.logs: list[str] = []
        # The browser's own warnings. The repeatable tier's
        # logs hold only what the engine printed.
        self.browser_logs: list[str] = []
        page.on("console", lambda m: self.browser_logs.append(m.text))
        self.errors: list[str] = []
        self.shots: dict[str, Pixels] = {}
        self.respawned = 0  # deaths already answered
        self.readings: dict[str, int] = {}
        self.hud = None  # loaded at the first HUD step
        self.probes: dict[str, dict] = {}
        self.results: list[dict] = []
        self.phase = "start"

    # ----- plumbing -----

    def record(self, check: str, ok: bool, detail: str = ""):
        self.results.append({"phase": self.phase, "check": check,
                             "ok": ok, "detail": detail})
        mark = "pass" if ok else "FAIL"
        print(f"  [{self.phase}] {check}: {mark} {detail}")

    def box(self):
        return self.page.locator("#game").bounding_box()

    def frames(self, n: int):
        """Let time pass: n manual frames in the repeatable
        tier, n * 16 ms of real time in the shipped tier."""
        if self.manual is not None:
            try:
                self.manual.step(n)
            except Exception as exc:  # a trap in the module (OOM)
                raise Fatal(f"engine step failed: {exc}") from exc
            self.logs[:] = self.manual.console
        else:
            self.page.wait_for_timeout(max(1, n) * 16)
        self.fatal_check()

    def fatal_check(self):
        if self.errors:
            raise Fatal(f"page error: {self.errors[0]}")

    def screenshot(self, name: str) -> Pixels:
        png = self.page.locator("#game").screenshot()
        (self.out / f"{name}.png").write_bytes(png)
        shot = Pixels(png)
        self.shots[name] = shot
        return shot

    def wait_for(self, what: str, test, timeout_s: float, frames=10):
        deadline = time.time() + timeout_s
        while not test():
            if time.time() > deadline:
                raise Fatal(f"timed out after {timeout_s}s waiting for {what}")
            self.frames(frames)

    # ----- steps -----

    def do_phase(self, step):
        self.phase = step["name"]

    def do_boot(self, step):
        self.wait_for("the main menu",
                      lambda: any("main menu active" in l for l in self.logs),
                      step.get("timeout_s", 120), frames=30)
        self.frames(step.get("settle_frames", 300))

    def do_wait_frames(self, step):
        self.frames(step["frames"])

    def do_wait_log(self, step):
        """Wait for a console line: `text` in it, or the regular
        expression `pattern` found in it."""
        pattern = step.get("pattern") or re.escape(step["text"])
        self.wait_for(f"console line /{pattern}/",
                      lambda: any(re.search(pattern, l) for l in self.logs),
                      step.get("timeout_s", 90), frames=30)

    def grab_point(self):
        """Where a player clicks to take the mouse: high on the
        canvas, in a menu's title band, where nothing is pressed.
        An unlocked menu cursor is under the pointer (PointerAt),
        so the canvas centre would land on a main menu item.
        Under the lock the pointer's place reaches no menu and
        the click stays at the centre."""
        b = self.box()
        if self.page.evaluate("() => !!document.pointerLockElement"):
            return b["x"] + b["width"] / 2, b["y"] + b["height"] / 2
        x, y = ui_to_canvas(*GRAB_AT, b["width"], b["height"])
        return b["x"] + x, b["y"] + y

    def do_hover(self, step):
        self.page.mouse.move(*self.grab_point())
        self.frames(2)

    def do_click_canvas(self, step):
        mark = len(self.browser_logs)
        self.page.mouse.click(*self.grab_point())
        self.frames(step.get("frames", 30))
        self.reclaim_lock(mark, step.get("frames", 30))

    def reclaim_lock(self, mark: int, frames: int, aim: bool = True):
        """Under xvfb Firefox sometimes refuses the lock a click
        asked for: the window is not the active one yet, or the
        lock was only just released for aiming. A player presses
        again; so does the driver, only when the browser gave
        one of those reasons since `mark`. It presses the middle
        button over an empty corner of the menu, where it does
        nothing but make the shell ask again. After a click that
        left the menu, mouse movement would turn the player's
        view, so it presses where it is (in a match the middle
        button only zooms while held)."""
        reasons = ("denied because the document is not focused",
                   "denied because the browser failed to lock")
        for _ in range(2):
            refused = any(reason in line for reason in reasons
                          for line in self.browser_logs[mark:])
            if not refused or self.page.evaluate(
                    "() => !!document.pointerLockElement"):
                return
            print("    lock refused by the browser: pressing again")
            if aim:
                self.do_ui_point({"at": [20, 20]})
            mark = len(self.browser_logs)
            self.page.mouse.down(button="middle")
            self.frames(2)
            self.page.mouse.up(button="middle")
            self.frames(frames)

    def do_ui_point(self, step):
        """Point at a spot of the 640x480 menu with real mouse
        motion. Without the pointer lock the shell sends the
        pointer's place (PointerAt) and an open menu's cursor
        sits under it, so the driver moves the pointer onto the
        spot where the menu draws that point (ui_to_canvas), as
        a player's mouse would.

        Under pointer lock Firefox turns synthetic moves into
        unreliable deltas (multi-step moves register about half,
        and a window-centre offset leaks in). So the driver aims
        as a player who pressed Esc would: it releases the lock
        through the browser API (document.exitPointerLock, the
        same state change as the user's Esc), aims unlocked,
        and the click that follows claims the lock again through
        the engine's grab."""
        if self.page.evaluate("() => !!document.pointerLockElement"):
            self.page.evaluate("() => document.exitPointerLock()")
            self.frames(4)
        b = self.box()
        x, y = ui_to_canvas(*step["at"], b["width"], b["height"])
        self.page.mouse.move(b["x"] + x, b["y"] + y, steps=4)
        self.frames(step.get("frames", 2))

    def do_ui_click(self, step):
        """Point (do_ui_point), then a real left click."""
        self.do_ui_point({"at": step["at"]})
        mark = len(self.browser_logs)
        self.page.mouse.down()
        self.frames(2)
        self.page.mouse.up()
        self.frames(step.get("frames", 30))
        self.reclaim_lock(mark, step.get("frames", 30),
                          aim=not step.get("leaves_menu"))

    def deaths(self) -> int:
        """Times the console has said the player died: a line
        about them other than their arrival or their chat."""
        line = re.compile(r"^UnnamedPlayer\^7 (?!entered)")
        return sum(1 for text in self.logs if line.search(text))

    def do_respawn_if_dead(self, step):
        """A bot can kill the player at any time. A player then
        presses fire; so does the driver, before it measures what
        only a living player can show."""
        if self.deaths() == self.respawned:
            return
        print("    the player was killed: respawning")
        self.frames(150)  # the game holds a corpse for a moment
        self.respawned = self.deaths()
        self.page.mouse.down()
        self.frames(2)
        self.page.mouse.up()
        self.frames(60)

    def do_key(self, step):
        self.page.keyboard.press(step["key"])
        self.frames(step.get("frames", 3))

    def do_hold_key(self, step):
        """Hold a real key down for `frames`, then release it."""
        self.page.keyboard.down(step["key"])
        self.frames(step["frames"])
        self.page.keyboard.up(step["key"])
        self.frames(step.get("after_frames", 10))

    def do_type(self, step):
        """Type text with real keystrokes."""
        self.page.keyboard.type(step["text"], delay=20)
        self.frames(step.get("frames", 5))

    def do_note_probe(self, step):
        """Repeatable tier only: remember the probe under a name
        for a later player_moved or player_fired check."""
        if self.manual is None:
            raise Fatal("note_probe needs the repeatable tier")
        self.probes[step["name"]] = self.manual.probe()

    def do_console(self, step):
        """Open the console with the console key, type a line,
        run it, close the console: all real keystrokes."""
        self.page.keyboard.press("Backquote")
        self.frames(10)
        self.page.keyboard.type(step["line"])
        self.frames(2)
        self.page.keyboard.press("Enter")
        self.frames(2)
        self.page.keyboard.press("Backquote")
        self.frames(step.get("frames", 10))

    def do_exec(self, step):
        """Repeatable tier only: run a console line through the
        debug hook (the shipped tier has no hook)."""
        if self.manual is None:
            raise Fatal("exec needs the repeatable tier")
        self.manual.exec(step["line"])
        self.frames(step.get("frames", 1))

    def probe_matches(self, expect: dict):
        probe = self.manual.probe()
        out = {}
        for key, want in expect.items():
            got = probe
            for part in key.split("."):
                got = got.get(part) if isinstance(got, dict) else None
            out[key] = (got == want, got)
        return out

    def do_wait_probe(self, step):
        if self.manual is None:
            raise Fatal("wait_probe needs the repeatable tier")
        self.wait_for(f"probe {step['expect']}",
                      lambda: all(ok for ok, _ in
                                  self.probe_matches(step["expect"]).values()),
                      step.get("timeout_s", 120), frames=10)

    def do_screenshot(self, step):
        self.screenshot(step["name"])

    def load_hud(self) -> Hud:
        if self.hud is None:
            self.hud = Hud(ROOT / "dist" / "baseoa")
        return self.hud

    def read_hud(self, field: str) -> int | None:
        return self.load_hud().read(self.screenshot(f"hud-{field}").image, field)

    def do_note_hud(self, step):
        """Remember a status bar number under a name."""
        value = self.read_hud(step["field"])
        if value is None:
            self.record(f"{step['field']} shown on the HUD", False, "none")
        else:
            self.readings[step["name"]] = value

    def do_hold_key_and_look(self, step):
        """Hold a key and take the picture while it is down."""
        self.page.keyboard.down(step["key"])
        self.frames(step.get("frames", 20))
        self.screenshot(step["name"])
        self.page.keyboard.up(step["key"])
        self.frames(30)

    def do_reload(self, step):
        """Reload the page, as a returning player does."""
        self.page.reload()
        focus(self.page)
        self.logs.clear()
        self.do_boot(step)

    # ----- checks -----

    def check_hud(self, step):
        """A status bar number against bounds, or against an
        earlier reading."""
        field = step["field"]
        value = self.read_hud(field)
        if step.get("hidden"):
            self.record(f"HUD {field} hidden", value is None,
                        f"read {value}")
            return
        since = self.readings.get(step.get("since"))
        tests = {"min": lambda v: value >= v, "max": lambda v: value <= v,
                 "below": lambda _: since is not None and value < since,
                 "same": lambda _: since is not None and value == since,
                 "differs": lambda _: since is not None and value != since}
        ok = value is not None and all(
            test(step[key]) for key, test in tests.items() if key in step)
        want = " ".join(f"{k} {step[k]}" for k in tests if k in step)
        if since is not None:
            want += f" ({since})"
        self.record(f"HUD {field} {want}", ok, f"read {value}")

    def check_screen(self, step):
        shot = self.screenshot(step["name"])
        white, lit = shot.white(), shot.lit()
        self.record("screen not blank", lit >= step.get("min_lit", 0.05),
                    f"lit {lit:.3f}")
        self.record("screen not mostly white",
                    white <= step.get("max_white", 0.10),
                    f"white {white:.3f}")

    def check_screen_changed(self, step):
        # held: judge the picture already taken under this name,
        # while a key was down.
        shot = (self.shots[step["name"]] if step.get("held")
                else self.screenshot(step["name"]))
        before = self.shots.get(step["since"])
        # A region, in menu coordinates, keeps the bars beside
        # the menu on wide canvases out of the fraction.
        if before and "region" in step:
            shot, before = (s.menu_area(step["region"])
                            for s in (shot, before))
        changed = shot.changed(before) if before else 0.0
        self.record(f"screen changed since {step['since']}",
                    changed >= step.get("min_changed", 0.2),
                    f"changed {changed:.3f}")

    def check_screen_matches(self, step):
        """The screen is back to an earlier one. A change since
        the last picture can be anything behind a menu; this
        says which menu is up."""
        shot = self.screenshot(step["name"])
        before = self.shots[step["to"]]
        if "region" in step:
            shot, before = (s.menu_area(step["region"])
                            for s in (shot, before))
        changed = shot.changed(before)
        self.record(f"screen matches {step['to']}",
                    changed <= step["max_changed"],
                    f"changed {changed:.3f}")

    def check_no_lag_graph(self, step):
        """A solo match shows no network lag graph."""
        like = self.load_hud().lag_graph(self.screenshot("lag").image)
        self.record("no network lag graph", like < 0.5,
                    f"likeness {like:.2f}")

    def check_console_clean(self, step):
        allowed = set(self.scenario.get("absent_from_packs", []))
        missing = sorted({m.group(1) for l in self.logs
                          for m in [IMAGE_MISS.search(l)] if m}
                         - allowed)
        self.record("no missing images", not missing,
                    ", ".join(missing[:5]) + (" ..." if len(missing) > 5 else ""))

    def check_cursor_hidden(self, step):
        cursor = self.page.evaluate(
            "() => getComputedStyle(document.getElementById('game')).cursor")
        self.record("system cursor hidden over the game",
                    cursor == "none", f"cursor {cursor!r}")

    def check_pointer_locked(self, step):
        locked = self.page.evaluate(
            "() => document.pointerLockElement === document.getElementById('game')")
        self.record("pointer locked after a click", locked)

    def check_pointer_free(self, step):
        locked = self.page.evaluate(
            "() => !!document.pointerLockElement")
        self.record("a menu leaves the mouse free", not locked)

    def check_probe(self, step):
        if self.manual is None:
            return
        for key, (ok, got) in self.probe_matches(step["expect"]).items():
            self.record(f"probe {key} == {step['expect'][key]!r}", ok,
                        f"got {got!r}")

    def check_player_moved(self, step):
        """Repeatable tier: the player walked at least min_units
        over the ground since the named probe."""
        if self.manual is None:
            return
        then = self.probes[step["since"]]["player"]["origin"]
        now = self.manual.probe()["player"]["origin"]
        units = math.dist(then[:2], now[:2])
        self.record(f"player moved since {step['since']}",
                    units >= step["min_units"], f"{units:.1f} units")

    def check_player_fired(self, step):
        """Repeatable tier: the same weapon holds less ammo than
        at the named probe."""
        if self.manual is None:
            return
        then = self.probes[step["since"]]["player"]
        now = self.manual.probe()["player"]
        self.record(f"player fired since {step['since']}",
                    now["weapon"] == then["weapon"]
                    and 0 <= now["ammo"] < then["ammo"],
                    f"weapon {then['weapon']} -> {now['weapon']}, "
                    f"ammo {then['ammo']} -> {now['ammo']}")

    def check_turn_speed(self, step):
        """Game time against real time: hold a turn key and
        compare the angle the picture turned with cl_yawspeed
        (140 degrees a second) over the time the key was down."""
        for _ in range(3):
            self.do_respawn_if_dead(step)
            before = self.screenshot(f"{step['name']}-before")
            start = time.monotonic()
            self.page.keyboard.down(step["key"])
            self.page.wait_for_timeout(step["ms"])
            self.page.keyboard.up(step["key"])
            held = time.monotonic() - start
            self.frames(30)
            after = self.screenshot(f"{step['name']}-after")
            if self.deaths() == self.respawned:
                break
        turned, match = left_turn_degrees(before.image, after.image)
        want = step["deg_per_s"] * held
        self.record("game speed matches real time",
                    match >= step["min_match"]
                    and abs(turned - want) <= step["tolerance"] * want,
                    f"turned {turned} degrees (match {match:.2f}) "
                    f"in {held * 1000:.0f} ms, want {want:.0f}")

    def check_log_once(self, step):
        """The console shows the line exactly once."""
        text = step["text"]
        count = sum(line.count(text) for line in self.logs)
        self.record(f"console line {text!r} appears once", count == 1,
                    f"seen {count} times")

    def check_game_time(self, step):
        """Repeatable tier: whether server time moved since the
        named probe. It stands still in a paused match."""
        if self.manual is None:
            return
        then = self.probes[step["since"]]["snap"]["time"]
        now = self.manual.probe()["snap"]["time"]
        want = step["runs"]
        self.record(f"game time {'runs' if want else 'stands'} "
                    f"since {step['since']}", (now != then) == want,
                    f"{then} -> {now}")

    def check_cursor_at(self, step):
        """Repeatable tier: the drawn UI cursor is where the
        driver aimed (probe cursor, canvas pixels)."""
        if self.manual is None:
            return
        probe = self.manual.probe()
        ux, uy = step["at"]
        w, h = probe["canvas"]
        want = ui_to_canvas(ux, uy, w, h)
        got = probe.get("cursor")
        ok = got is not None and abs(got[0] - want[0]) <= 2 \
            and abs(got[1] - want[1]) <= 2
        self.record(f"UI cursor drawn at {step['at']}", ok,
                    f"want {want[0]:.1f},{want[1]:.1f} got {got}")

    def check_heap(self, step):
        if self.manual is None:
            return
        heap = self.manual.probe()["heap_bytes"]
        limit = step["max_mb"] * 1024 * 1024
        self.record(f"heap under {step['max_mb']} MB", heap <= limit,
                    f"heap {heap / 1048576:.0f} MB")

    def check_resources(self, step):
        """Repeatable tier: what the page keeps resident, and what
        the engine reads of the packs. Pack archives rest in
        storage and are read by range, so at the menu and in a
        map: the module heap is far below the archives' weight,
        no archive bytes crossed the shell as a value, the only
        pack-derived state in the module is the central
        directories, and no read came near a whole pack.
        Bounds are in the step; `report` prints the numbers.
        """
        if self.manual is None:
            return
        probe = self.manual.probe()
        io = probe.get("io") or {}
        mb = 1 << 20
        name = step.get("name", "resources")
        archives = probe.get("pack_open_bytes", 0)
        heap = probe["heap_bytes"]
        directories = probe.get("pack_dir_bytes", 0)
        by_pack = io.get("byPack", {})
        whole = {n: p for n, p in by_pack.items()
                 if p.get("size") and (p["longest"] >= p["size"]
                                       or p["bytes"] >= p["size"] * step["max_pack_fraction"])}
        boot = io.get("bootReads") or {}
        numbers = (f"heap {heap / mb:.1f} MB, archives open {archives / mb:.0f} MB "
                   f"({probe.get('packs')} mounted), directories {directories / mb:.2f} MB, "
                   f"reads {io.get('reads')} / {io.get('bytes', 0) / mb:.2f} MB, "
                   f"longest {io.get('longest', 0) / mb:.2f} MB, "
                   f"boot {boot.get('reads')} reads / {boot.get('bytes', 0) / mb:.2f} MB")
        if step.get("report"):
            print(f"[resources:{name}] {numbers}", flush=True)
            for n, p in sorted(by_pack.items()):
                print(f"[resources:{name}]   {n}: size {p['size']}, "
                      f"{p['reads']} reads, {p['bytes']} bytes, longest {p['longest']}",
                      flush=True)
        self.record(f"{name}: heap under {step['max_heap_mb']} MB",
                    heap <= step["max_heap_mb"] * mb, numbers)
        self.record(f"{name}: packs are open, and the heap is not their weight",
                    archives > 0 and heap * step["min_archive_ratio"] <= archives,
                    f"heap {heap / mb:.1f} MB, archives {archives / mb:.0f} MB")
        self.record(f"{name}: no archive bytes crossed the shell as a value",
                    io.get("packBytesResident") == 0
                    and io.get("packCompletions", 0) >= probe.get("packs", 1),
                    f"{io.get('packBytesResident')} bytes, "
                    f"{io.get('packCompletions')} handle answers")
        self.record(f"{name}: central directories are the pack-derived state",
                    0 < directories <= step["max_dir_mb"] * mb,
                    f"{directories / mb:.2f} MB of {step['max_dir_mb']} MB")
        self.record(f"{name}: no read failed", io.get("failed") == 0,
                    f"{io.get('failed')} of {io.get('reads')}")
        self.record(f"{name}: reads are ranges, no pack read whole",
                    not whole and io.get("longest", 0) <= step["max_read_mb"] * mb,
                    f"longest {io.get('longest', 0) / mb:.2f} MB of {step['max_read_mb']} MB"
                    + (f"; whole: {sorted(whole)}" if whole else ""))
        if step.get("max_total_read_mb") is not None:
            self.record(f"{name}: total read under {step['max_total_read_mb']} MB",
                        io.get("bytes", 0) <= step["max_total_read_mb"] * mb,
                        f"{io.get('bytes', 0) / mb:.2f} MB")
        if step.get("max_boot_read_mb") is not None:
            self.record(f"{name}: boot read under {step['max_boot_read_mb']} MB",
                        boot.get("bytes", 1 << 60) <= step["max_boot_read_mb"] * mb,
                        f"{boot.get('bytes', 0) / mb:.2f} MB")

    # ----- run -----

    def run(self):
        steps = self.scenario["steps"]
        for i, step in enumerate(steps):
            kind = next(iter(step))
            handler = getattr(self, f"{kind}_{step[kind]}", None)
            if handler is None:
                raise ValueError(f"unknown step {step}")
            try:
                handler(step)
                self.fatal_check()
            except Fatal as exc:
                self.record("journey continues", False, str(exc))
                for rest in steps[i + 1:]:
                    k = next(iter(rest))
                    if k == "do" and rest[k] == "phase":
                        self.phase = rest["name"]
                    elif k == "check":
                        self.results.append({"phase": self.phase,
                                             "check": rest[k], "ok": None,
                                             "detail": "skipped"})
                return


def serve(directory: Path):
    class Quiet(SimpleHTTPRequestHandler):
        def log_message(self, *_args):
            pass
    server = ThreadingHTTPServer(
        ("127.0.0.1", 0), functools.partial(Quiet, directory=str(directory)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def focus(page):
    """Give the page window focus, as a player's first click on
    the window does. Under xvfb, with no window manager, a new
    Firefox page often lacks it, and the browser then refuses
    the pointer lock."""
    page.bring_to_front()


def video_options(args, out: Path, viewport) -> dict:
    if not args.video:
        return {}
    return {"record_video_dir": str(out / "video"),
            "record_video_size": {"width": viewport[0],
                                  "height": viewport[1]}}


def load_scenario(path: Path) -> dict:
    """A scenario with its {"use": part} steps replaced by the
    steps of journeys/parts/<part>.json."""
    scenario = json.loads(path.read_text())

    def expand(steps):
        for step in steps:
            if "use" in step:
                part = JOURNEYS / "parts" / f"{step['use']}.json"
                yield from expand(json.loads(part.read_text()))
            else:
                yield step

    scenario["steps"] = list(expand(scenario["steps"]))
    return scenario


def run_shipped(args, scenario, viewport, out: Path) -> list[dict]:
    from playwright.sync_api import sync_playwright
    w, h, dpr = viewport
    server = serve(Path(args.dist))
    try:
        with sync_playwright() as p:
            browser = smoke._launch_browser(p, args)
            context = browser.new_context(
                viewport={"width": w, "height": h}, device_scale_factor=dpr,
                **video_options(args, out, viewport))
            page = context.new_page()
            journey = Journey(page, out, scenario)
            page.on("console", lambda m: journey.logs.append(m.text))
            page.on("pageerror", lambda e: journey.errors.append(str(e)[:300]))
            page.goto(f"http://127.0.0.1:{server.server_address[1]}/raw.html")
            focus(page)
            journey.run()
            (out / "console.log").write_text("\n".join(journey.logs))
            context.close()  # finishes the video
            browser.close()
            return journey.results
    finally:
        server.shutdown()


def run_repeatable(args, scenario, viewport, out: Path) -> list[dict]:
    w, h, dpr = viewport
    results: list[dict] = []
    cmds = ["+set fixedtime 50", f"+set harness_seed {args.seed}"]
    run_args = argparse.Namespace(browser=args.browser, full=True,
                                  timeout=args.timeout, viewport=(w, h),
                                  context_options=video_options(
                                      args, out, viewport))

    def drive(manual):
        focus(manual.page)
        journey = Journey(manual.page, out, scenario, manual=manual)
        manual.page.on("pageerror",
                       lambda e: journey.errors.append(str(e)[:300]))
        journey.logs[:] = manual.console
        try:
            journey.run()
        finally:
            results.extend(journey.results)
            (out / "browser.log").write_text("\n".join(journey.browser_logs))

    console, _ = smoke.run_engine(run_args, cmds, Path(args.dist), drive=drive)
    (out / "console.log").write_text("\n".join(console))
    failed = [l for l in console if l.startswith("DRIVE FAILED")]
    if failed:
        results.append({"phase": "driver", "check": "driver ran",
                        "ok": False, "detail": failed[0]})
    return results


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--tier", choices=["shipped", "repeatable"], default="shipped")
    ap.add_argument("--scenario", default=None,
                    help="scenario JSON (default: scenarios/<tier>-journey.json)")
    ap.add_argument("--journeys", action="store_true",
                    help="every core journey in journeys/, each on a "
                         "fresh profile, at 800x600@1")
    ap.add_argument("--journey", action="append",
                    help="one core journey by name, repeatable")
    ap.add_argument("--video", action="store_true",
                    help="record each run to <out>/<run>/video/")
    ap.add_argument("--dist", default=None,
                    help="build to test (default dist/ for shipped, "
                         "dist-debug/ for repeatable)")
    ap.add_argument("--viewport", type=parse_viewport, action="append",
                    help="WxH@DPR, repeatable (default: the matrix "
                         + ", ".join(VIEWPORTS) + ")")
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout", type=int, default=600)
    ap.add_argument("--out", default=str(OUT))
    ap.add_argument("--browser", choices=["firefox", "chromium"], default="firefox")
    args = ap.parse_args()

    if (not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 3840x2160x24",
             sys.executable, str(Path(__file__).resolve())] + sys.argv[1:],
            env=env)

    if args.journeys or args.journey:
        paths = [JOURNEYS / f"{name}.json" for name in args.journey or []] \
            or sorted(JOURNEYS.glob("*.json"))
        viewports = args.viewport or [parse_viewport("800x600@1")]
    else:
        paths = [Path(args.scenario) if args.scenario else
                 SCENARIOS / f"{args.tier}-journey.json"]
        viewports = args.viewport or [parse_viewport(v) for v in VIEWPORTS]

    summary = {}
    for scenario_path in paths:
        scenario = load_scenario(scenario_path)
        # A journey names its own tier and so its build.
        tier = scenario.get("tier", args.tier)
        dist = args.dist or str(
            ROOT / ("dist" if tier == "shipped" else "dist-debug"))
        if not smoke.is_raw_dist(dist):
            print(f"no raw build in {dist}; run ./tools/build.sh"
                  + (" --debug" if tier == "repeatable" else ""),
                  file=sys.stderr)
            return 2
        run_args = argparse.Namespace(**{**vars(args), "dist": dist})
        for vp in viewports:
            label = f"{vp[0]}x{vp[1]}@{vp[2]:g}"
            name = f"{tier}-{label}"
            if args.journeys or args.journey:
                name = f"{scenario_path.stem}-{label}"
                label = f"{scenario_path.stem} {label}"
            out = Path(args.out) / name
            shutil.rmtree(out, ignore_errors=True)
            out.mkdir(parents=True)
            print(f"=== {tier} {scenario_path.stem} at {label} ===")
            runner = run_shipped if tier == "shipped" else run_repeatable
            results = runner(run_args, scenario, vp, out)
            (out / "results.json").write_text(json.dumps(results, indent=1))
            summary[label] = results

    print("\n=== summary ===")
    ok = True
    for label, results in summary.items():
        failed = [r for r in results if r["ok"] is False]
        skipped = [r for r in results if r["ok"] is None]
        phases = sorted({r["phase"] for r in failed},
                        key=[r["phase"] for r in results].index)
        ok &= not failed and not skipped and bool(results)
        print(f"{label}: {len(results) - len(failed) - len(skipped)} pass, "
              f"{len(failed)} fail, {len(skipped)} skipped"
              + (f"; failing phases: {', '.join(phases)}" if phases else ""))
    print("E2E JOURNEY:", "pass" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
