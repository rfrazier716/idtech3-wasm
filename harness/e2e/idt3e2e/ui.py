"""Menus and screens of a game, from its "ui" binding. Points are
coordinates of the virtual screen the engine's UI draws on."""

from __future__ import annotations

import re
from pathlib import Path

from .hud import Hud

IMAGE_MISS = re.compile(r"R_FindImageFile could not find '([^']+)'")


class Ui:
    def __init__(self, data: dict, packs: Path):
        self.data = data["ui"]
        self.hud_spec = data["hud"]
        self.packs = packs
        self.size = tuple(self.data["size"])
        self._hud = None

    def at(self, name: str) -> tuple:
        return tuple(self.data["points"][name])

    def to_canvas(self, x: float, y: float, w: float, h: float):
        """Wide screens scale by height and centre with a bias."""
        sw, sh = self.size
        if w * sh > h * sw:
            return x * h / sh + 0.5 * (w - h * sw / sh), y * h / sh
        return x * w / sw, y * w / sw

    def part(self, image, region: str = "body"):
        (x0, y0), (x1, y1) = self.data["regions"][region]
        box = (*self.to_canvas(x0, y0, *image.size),
               *self.to_canvas(x1, y1, *image.size))
        return image.crop(tuple(int(v) for v in box))

    def missing_images(self, logs) -> list[str]:
        found = {m.group(1) for line in logs
                 for m in [IMAGE_MISS.search(line)] if m}
        return sorted(found - set(self.data["absent_images"]))

    @property
    def hud(self) -> Hud:
        if self._hud is None:
            self._hud = Hud(self.hud_spec, self.packs, self.size)
        return self._hud

    def point(self, player, at):
        """Point with real mouse motion. The menu cursor is grabbed
        and moves by deltas, and Firefox makes poor deltas of
        synthetic moves under the lock, so: release the lock (what
        a player's Esc does), push the cursor into its top-left
        clamp, then move by the target's offset."""
        page = player.page
        if page.evaluate("() => !!document.pointerLockElement"):
            page.evaluate("() => document.exitPointerLock()")
            player.wait(4)
        b = player.box()
        page.mouse.move(b["x"] + b["width"] - 1, b["y"] + b["height"] - 1)
        player.wait(1)
        page.mouse.move(b["x"], b["y"], steps=4)
        player.wait(1)
        # OpenArena clamps at x = -(the side bar in canvas pixels).
        w, h = page.evaluate("() => [document.getElementById('game').width,"
                             " document.getElementById('game').height]")
        bar = max(0.0, 0.5 * (w - h * self.size[0] / self.size[1]))
        page.mouse.move(b["x"] + at[0] + bar, b["y"] + at[1], steps=4)
        player.wait(2)

    def click(self, player, name: str, frames: int = 120,
              leaves_menu: bool = False):
        self.point(player, self.at(name))
        mark = len(player.logs)
        player.click_button(frames)
        # After a click that left the menu, moving turns the view.
        player.reclaim_lock(
            mark, frames,
            None if leaves_menu else
            lambda: self.point(player, self.at("rest")))

    def boot(self, player, timeout_s: int = 180):
        """To the main menu, mouse taken."""
        player.wait_log(self.data["boot_log"], timeout_s)
        player.wait(300)
        menu = player.screenshot("boot-menu")
        player.click_canvas()
        return menu

    def follow(self, player, flow: str, shot: str):
        """Click through a named menu path to its destination."""
        path = self.data["flows"][flow]
        del player.logs[:]
        for i, (point, frames) in enumerate(path["clicks"]):
            self.click(player, point, frames,
                       leaves_menu=i == len(path["clicks"]) - 1)
        player.wait_log(path["wait_log"], 180)
        player.wait(300)
        return player.screenshot(shot)

    def deaths(self, player) -> int:
        """Times the console has said the player died."""
        line = re.compile(self.data["death_line"])
        return sum(1 for text in player.logs if line.search(text))

    def respawn_if_dead(self, player, seen: int) -> int:
        """A bot can kill the player at any time; a player then
        presses fire. Returns the deaths answered."""
        if self.deaths(player) == seen:
            return seen
        player.wait(150)
        seen = self.deaths(player)
        player.click_button(60)
        return seen
