"""OpenArena plugin: what this game's numbers mean.

The numbers follow engine/code/game (bg_public.h entity_event_t,
bg_misc.c bg_itemlist); OpenArena's modules are what runs."""

from pathlib import Path

from framework import Game

EV_JUMP = 14
EV_ITEM_PICKUP = 19
EVENT_BITS = 0x300  # EV_EVENT_BITS, set on repeated events

ITEMS = {9: "weapon_shotgun"}

GAME = Game(
    name="openarena",
    map_dir=Path(__file__).resolve().parents[2] / "maps" / "build",
    startup=("+set sv_pure 0", "+set g_gametype 0", "+set g_doWarmup 0"),
)


def happened(timeline) -> list[tuple[int, str]]:
    """The player's events this plugin names, in order."""
    events, lost = timeline.player_events()
    if lost:
        raise AssertionError(f"{lost} player events lost between snapshots")
    out = []
    for e in events:
        code = e.code & ~EVENT_BITS
        if code == EV_JUMP:
            out.append((e.time, "jump"))
        elif code == EV_ITEM_PICKUP:
            out.append((e.time, "pickup " + ITEMS.get(e.parm, str(e.parm))))
    return out


from .scenarios import jump  # noqa: E402,F401  (registers itself)
