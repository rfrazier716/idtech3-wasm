#!/usr/bin/env python3
"""Generate t_duel.map + t_duel.caulk.json via caulk-mcp.

Covers #161 (frag a bot, scoreboard) and #162 (match end,
intermission, next map; frag limit 1 is scenario-side).

Layout (axis-aligned boxes, stress palette):
  Square room interior x[-384,384] y[-384,384], floor z=0,
  ceiling z=256, no cover. West half blue, east half orange, so
  orientation and which side a player is on read at a glance;
  a yellow trim strip marks the midline x[-8,8] (top z=2).
  Two spawns facing each other across the room: west spawn
  (-256,0,24) angle 0 (facing +X), east spawn (256,0,24)
  angle 180 (facing -X); origin z=24 so feet rest on the floor.
  One weapon between them: weapon_rocketlauncher at center
  (0,0,24) with ammo_rockets beside it at (0,-128,24). Rocket
  launcher chosen because one direct hit frags, keeping the
  bot-frag journey short and unambiguous.
  Bot navigation comes from the AAS bake (build_maps.py --aas).
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

ROOM = (-384, -384, 384, 384)       # interior rect
CEIL = 256
T = 16                              # wall thickness


def build(m):
    x0, y0, x1, y1 = ROOM

    # Floors and ceilings, split at the midline by half.
    m.slab("floor_w", (x0, y0, 0, y1), -16, 0, "blue", "floor")
    m.slab("floor_e", (0, y0, x1, y1), -16, 0, "orange", "floor")
    m.slab("ceiling_w", (x0, y0, 0, y1), CEIL, CEIL + 16,
           "blue", "ceiling")
    m.slab("ceiling_e", (0, y0, x1, y1), CEIL, CEIL + 16,
           "orange", "ceiling")

    # Midline marker strip.
    m.slab("midline", (-8, y0, 8, y1), 0, 2, "yellow", "trim")

    # Walls: west blue, east orange, north/south split by half.
    m.wall("wall_w", (x0 - T, y0 - T, 0), (x0, y1 + T, CEIL), "blue")
    m.wall("wall_e", (x1, y0 - T, 0), (x1 + T, y1 + T, CEIL), "orange")
    m.wall("wall_s_w", (x0, y0 - T, 0), (0, y0, CEIL), "blue")
    m.wall("wall_s_e", (0, y0 - T, 0), (x1, y0, CEIL), "orange")
    m.wall("wall_n_w", (x0, y1, 0), (0, y1 + T, CEIL), "blue")
    m.wall("wall_n_e", (0, y1, 0), (x1, y1 + T, CEIL), "orange")

    # Entities.
    m.spawn("spawn_w", (-256, 0, 24), angle=0)
    m.spawn("spawn_e", (256, 0, 24), angle=180)
    m.entity("weapon", "weapon_rocketlauncher", origin=(0, 0, 24))
    m.entity("ammo", "ammo_rockets", origin=(0, -128, 24))
    for i, (lx, ly) in enumerate(((-192, -192), (-192, 192),
                                  (192, -192), (192, 192))):
        m.light(f"light_{i}", (lx, ly, 224), intensity=300)


def main():
    m = CaulkMap("t_duel", HERE / "t_duel.caulk.json")
    build(m)
    m.finish(
        HERE / "t_duel.map",
        # Caulk's openarena pack declares weapon_rocketlauncher
        # and ammo_rockets, so no unknown classnames are expected.
        allow_unknown=set(),
        expect_census={
            "worldspawn": 1,
            "info_player_deathmatch": 2,
            "weapon_rocketlauncher": 1,
            "ammo_rockets": 1,
            "light": 4,
        })


if __name__ == "__main__":
    main()
