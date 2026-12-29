#!/usr/bin/env python3
"""Generate t_move.map + t_move.caulk.json via caulk-mcp.

Covers #154 (walk/strafe/turn/crouch waypoints), #155 (jump
pickup), #163 (pause/resume, no extra geometry).

Layout (axis-aligned boxes, stress palette):
  Hall interior x[-384,384] y[-384,384], floor z=0, ceiling z=256,
  blue zone. Spawn at origin, angle 0 (facing +X), origin z=24 so
  feet rest on the floor (standing bbox z[-24,32]).
  Four waypoint pickups 256 units out on each axis, so one held
  movement key from spawn reaches each: ahead ammo_bullets (256,0),
  behind ammo_shells (-256,0), left ammo_cells (0,256), right
  ammo_grenades (0,-256). Ammo classnames are distinct (event
  identification) and always take at spawn loadout, unlike
  health/armor which refuse at full.
  Crouch passage east: opening in the east wall y[-48,48], clear
  height 48 (blocks 56-tall standing, admits 40-tall crouched),
  x[384,448], into an orange alcove x[448,640] y[-96,96] holding
  ammo_rockets at (544,0).
  Jump pad southwest diagonal (-256,-256), off every axis route:
  yellow trim slab 96x96, top z=4. weapon_shotgun suspended
  (spawnflags 1) at z=84, 60 above the standing origin (z=24):
  item touch reaches 36 vertically so standing misses, a jump
  rising ~45 takes it.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

HALL = (-384, -384, 384, 384)       # interior rect
ALCOVE = (448, -96, 640, 96)        # interior rect, east
PASS_Y = (-48, 48)                  # crouch opening span
CEIL = 256
ALCOVE_CEIL = 192
CROUCH_CLEAR = 48
T = 16                              # wall thickness


def build(m):
    x0, y0, x1, y1 = HALL
    ax0, ay0, ax1, ay1 = ALCOVE
    py0, py1 = PASS_Y

    # Floors and ceilings.
    m.slab("hall_floor", HALL, -16, 0, "blue", "floor")
    m.slab("hall_ceiling", HALL, CEIL, CEIL + 16, "blue", "ceiling")
    m.slab("pass_floor", (x1, py0, ax0, py1), -16, 0, "orange", "floor")
    m.slab("alcove_floor", ALCOVE, -16, 0, "orange", "floor")
    m.slab("alcove_ceiling", ALCOVE, ALCOVE_CEIL, ALCOVE_CEIL + 16,
           "orange", "ceiling")

    # Hall walls; east wall split around the crouch opening, with a
    # lintel above it leaving exactly CROUCH_CLEAR of headroom.
    m.wall("hall_wall_w", (x0 - T, y0 - T, 0), (x0, y1 + T, CEIL), "blue")
    m.wall("hall_wall_s", (x0, y0 - T, 0), (x1 + T, y0, CEIL), "blue")
    m.wall("hall_wall_n", (x0, y1, 0), (x1 + T, y1 + T, CEIL), "blue")
    m.wall("hall_wall_e_s", (x1, y0, 0), (x1 + T, py0, CEIL), "blue")
    m.wall("hall_wall_e_n", (x1, py1, 0), (x1 + T, y1, CEIL), "blue")
    m.box("pass_lintel", (x1, py0, CROUCH_CLEAR), (ax0, py1, CEIL),
          "e2e/orange_upper")

    # Passage side walls and alcove walls (west side is the hall's
    # east wall plus the lintel; opening continues into alcove).
    m.wall("pass_wall_s", (x1, py0 - T, 0), (ax0, py0, CROUCH_CLEAR), "orange")
    m.wall("pass_wall_n", (x1, py1, 0), (ax0, py1 + T, CROUCH_CLEAR), "orange")
    m.wall("alcove_wall_e", (ax1, ay0 - T, 0), (ax1 + T, ay1 + T, ALCOVE_CEIL),
           "orange")
    m.wall("alcove_wall_s", (ax0, ay0 - T, 0), (ax1, ay0, ALCOVE_CEIL), "orange")
    m.wall("alcove_wall_n", (ax0, ay1, 0), (ax1, ay1 + T, ALCOVE_CEIL), "orange")
    # Fill above alcove ceiling beside the passage lintel so the
    # alcove west side is sealed outside the opening.
    m.wall("alcove_wall_w_s", (ax0 - T, ay0, 0), (ax0, py0, ALCOVE_CEIL), "orange")
    m.wall("alcove_wall_w_n", (ax0 - T, py1, 0), (ax0, ay1, ALCOVE_CEIL), "orange")

    # Trim pillars inset at hall corners: scale/color reference,
    # clear of every axis route.
    for i, (px, py) in enumerate(((-352, -352), (-352, 352),
                                  (352, -352), (352, 352))):
        m.box(f"pillar_{i}", (px - 16, py - 16, 0), (px + 16, py + 16, CEIL),
              "e2e/blue_trim")

    # Jump pad: marked slab under the suspended weapon.
    m.slab("jump_pad", (-304, -304, -208, -208), 0, 4, "yellow", "trim")

    # Entities.
    m.spawn("spawn", (0, 0, 24), angle=0)
    m.entity("pickup_ahead", "ammo_bullets", origin=(256, 0, 24))
    m.entity("pickup_behind", "ammo_shells", origin=(-256, 0, 24))
    m.entity("pickup_left", "ammo_cells", origin=(0, 256, 24))
    m.entity("pickup_right", "ammo_grenades", origin=(0, -256, 24))
    m.entity("pickup_crouch", "ammo_rockets", origin=(544, 0, 24))
    m.entity("jump_weapon", "weapon_shotgun", origin=(-256, -256, 84),
             properties={"spawnflags": 1})
    for i, (lx, ly) in enumerate(((-256, -256), (-256, 256),
                                  (256, -256), (256, 256))):
        m.light(f"light_hall_{i}", (lx, ly, 224), intensity=300)
    m.light("light_alcove", (544, 0, 160), intensity=300)


def main():
    m = CaulkMap("t_move", HERE / "t_move.caulk.json")
    build(m)
    m.finish(
        HERE / "t_move.map",
        # Caulk's openarena pack declares ammo_rockets and
        # weapon_shotgun but not these four ammo classnames.
        allow_unknown={"ammo_bullets", "ammo_shells", "ammo_cells",
                       "ammo_grenades"},
        expect_census={
            "worldspawn": 1,
            "info_player_deathmatch": 1,
            "ammo_bullets": 1,
            "ammo_shells": 1,
            "ammo_cells": 1,
            "ammo_grenades": 1,
            "ammo_rockets": 1,
            "weapon_shotgun": 1,
            "light": 5,
        })


if __name__ == "__main__":
    main()
