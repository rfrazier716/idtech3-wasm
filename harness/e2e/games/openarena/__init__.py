"""OpenArena plugin: what this game's numbers mean.

The numbers follow engine/code/game (bg_public.h entity_event_t,
bg_misc.c bg_itemlist); OpenArena's modules are what runs."""

from pathlib import Path

from framework import Game

from .tables import (EVENT_BITS, EVENTS, ITEMS)

GAME = Game(
    name="openarena",
    map_dir=Path(__file__).resolve().parents[2] / "maps" / "build",
    golden_dir=Path(__file__).resolve().parent / "goldens",
    startup=("+set sv_pure 0", "+set g_gametype 0", "+set g_doWarmup 0"),
)


def happened(timeline) -> list[tuple[int, str]]:
    """The player's events this plugin names, in order."""
    events, lost = timeline.player_events()
    if lost:
        raise AssertionError(f"{lost} player events lost between snapshots")
    out = []
    for e in events:
        name = EVENTS.get(e.code & ~EVENT_BITS)
        if name == "pickup":
            name = "pickup " + ITEMS.get(e.parm, str(e.parm))
        if name:
            out.append((e.time, name))
    return out


def names(timeline) -> list[str]:
    return [name for _, name in happened(timeline)]


from .scenarios import (arsenal, duel, hazard, items, jump, move,  # noqa: E402,F401
                        journeys, pause)
from . import views  # noqa: E402,F401
