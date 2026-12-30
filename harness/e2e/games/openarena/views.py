"""#165 and #166: golden views of the menus and of t_gallery."""

from framework.plugin import Goldens, View

from . import GAME

# The protocol number, bottom left of the main menu.
VERSION_LINE = ("protocol line", (0, 0.96, 0.25, 1), 0.02)
# Small things a whole-view limit would not notice.
LOGO = (0, 0.08, 1, 0.25)  # animated
PLAYER_HEAD = ("player head and name", (0.3, 0.64, 0.7, 0.85), 0.02)
DYNAMIC_LIGHTS = ("dynamic lights row", (0.25, 0.505, 0.68, 0.535), 0.03)
BOT_ENTRIES = ("bot entries", (0.36, 0.245, 0.64, 0.355), 0.04)
HUD = ("status bar", (0, 0.85, 0.65, 1), 0.01)


def stand(name: str, x: int, y: int = -160, yaw: int = 90, **options):
    return View(name, 0.02, steps=(("cmd", f"setviewpos {x} {y} 24 {yaw}"),
                                   ("wait", 100)), **options)


GALLERY = Goldens(
    "gallery", "world", map="t_gallery",
    startup=("+set g_gametype 0", "+set g_doWarmup 0"),
    views=(
        # The bot joins, then stands still on the player pedestal.
        View("spawn", 0.02, steps=(("cmd", "addbot sarge 1"), ("wait", 2),
                                   ("cmd", "set bot_pause 1"),
                                   ("wait", 150)), regions=(HUD,)),
        stand("textures", -384),
        stand("lighting", 0),
        stand("sky", 384),
        stand("items", 768),
        stand("player", 1152),
    ))

MENUS = Goldens(
    "menus", "menu",
    views=(
        View("main", 0.05, regions=(VERSION_LINE,), masked=(LOGO,)),
        View("single-player", 0.05, keys=("Enter",),
             regions=(PLAYER_HEAD,)),
        View("setup", 0.05, keys=("ArrowDown", "ArrowDown", "Enter")),
        View("game-options", 0.05,
             keys=("ArrowDown", "ArrowDown", "Enter", "ArrowDown",
                   "ArrowDown", "ArrowDown", "Enter"),
             regions=(DYNAMIC_LIGHTS,)),
    ))

IN_GAME = Goldens(
    "in-game-menu", "menu", map="t_gallery",
    startup=("+set g_gametype 0", "+set g_doWarmup 0"),
    views=(View("open", 0.05, keys=("Escape",),
                regions=(BOT_ENTRIES,)),))

for goldens in (GALLERY, MENUS, IN_GAME):
    GAME.goldens[goldens.name] = goldens
