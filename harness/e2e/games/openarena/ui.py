"""OpenArena's menus and status bar, as a player sees them.
Points are 640x480 menu coordinates (q3_ui/*.c)."""

from __future__ import annotations

import re
import zipfile
from functools import lru_cache
from pathlib import Path

from .hud import Hud

PACKS = Path(__file__).resolve().parents[4] / "dist" / "baseoa"
IMAGE_MISS = re.compile(r"R_FindImageFile could not find '([^']+)'")
# Named by the menus and in no pack.
ABSENT = {"gfx/2d/sunflare"}
# The part of the menu that tells one screen from another.
BODY = ((130, 0), (510, 330))

SINGLE_PLAYER, SETUP = (320, 148), (320, 216)
FIGHT, SKILL_2 = (576, 448), (320, 185)
LEAVE_ARENA = (320, 351)


def to_canvas(x: float, y: float, w: float, h: float):
    """Wide screens scale by height and centre with a bias."""
    if w * 480 > h * 640:
        return x * h / 480 + 0.5 * (w - h * 640 / 480), y * h / 480
    return x * w / 640, y * w / 640


def part(image, region=BODY):
    (x0, y0), (x1, y1) = region
    box = (*to_canvas(x0, y0, *image.size), *to_canvas(x1, y1, *image.size))
    return image.crop(tuple(int(v) for v in box))


def missing_images(logs) -> list[str]:
    found = {m.group(1) for line in logs
             for m in [IMAGE_MISS.search(line)] if m}
    return sorted(found - ABSENT)


@lru_cache(maxsize=1)
def hud() -> Hud:
    return Hud(PACKS)


def point(player, at):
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
    bar = max(0.0, 0.5 * (w - h * 640 / 480))
    page.mouse.move(b["x"] + at[0] + bar, b["y"] + at[1], steps=4)
    player.wait(2)


def click(player, at, frames: int = 120, leaves_menu: bool = False):
    point(player, at)
    mark = len(player.logs)
    player.click_button(frames)
    # After a click that left the menu, moving would turn the view.
    player.reclaim_lock(mark, frames,
                        None if leaves_menu else lambda: point(player, (20, 20)))


def boot(player, timeout_s: int = 180):
    """To the main menu, mouse taken."""
    player.wait_log("main menu active", timeout_s)
    player.wait(300)
    menu = player.screenshot("boot-menu")
    player.click_canvas()
    return menu


def fight(player, shot: str = "in-map"):
    """Main menu to a match, by clicks alone."""
    del player.logs[:]
    click(player, SINGLE_PLAYER)
    click(player, FIGHT)
    click(player, SKILL_2, 60)
    click(player, FIGHT, 60, leaves_menu=True)
    player.wait_log("------- Game Initialization -------", 180)
    player.wait(300)
    return player.screenshot(shot)


def deaths(player) -> int:
    """Times the console has said the player died."""
    line = re.compile(r"^UnnamedPlayer\^7 (?!entered)")
    return sum(1 for text in player.logs if line.search(text))


def respawn_if_dead(player, seen: int) -> int:
    """A bot can kill the player at any time; a player then
    presses fire. Returns the deaths answered."""
    if deaths(player) == seen:
        return seen
    player.wait(150)
    seen = deaths(player)
    player.click_button(60)
    return seen
