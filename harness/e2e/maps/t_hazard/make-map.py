#!/usr/bin/env python3
"""Generate t_hazard.map + t_hazard.caulk.json via caulk-mcp.

Covers #160 (death/respawn): walk into the pit, press attack,
expect health zero, death recorded, respawn at spawn with 125
health and starting weapons.

Layout (axis-aligned boxes, stress palette):
  Room interior x[-256,512] y[-256,256], floor z=0, ceiling
  z=256, blue zone. Spawn at origin, angle 0 (facing +X), origin
  z=24 so feet rest on the floor (standing bbox z[-24,32]).
  Pit opening x[192,448] y[-128,128] in the floor, its near lip
  192 units ahead of spawn (a few steps), shaft walls and pit
  floor at z=-256 in orange, sealed below. A yellow trim lip
  (16 wide, 4 tall, step-over height) frames the opening so the
  hazard reads in screenshots; floor remains around the pit on
  all four sides.
  trigger_hurt brush fills the pit bottom x[192,448]
  y[-128,128] z[-256,-192] with dmg 1000 and spawnflags 8
  (NO_PROTECTION in g_trigger.c hurt_touch: nothing stops the
  damage), so one touch kills at once from any health/armor the
  scenario can hold. Falling in is the only route to it.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

ROOM = (-256, -256, 512, 256)       # interior rect
PIT = (192, -128, 448, 128)         # pit opening rect
CEIL = 256
PIT_FLOOR = -256
T = 16                              # wall thickness


def build(m):
    x0, y0, x1, y1 = ROOM
    px0, py0, px1, py1 = PIT

    # Ceiling and room walls (blue).
    m.slab("room_ceiling", ROOM, CEIL, CEIL + T, "blue", "ceiling")
    m.wall("room_wall_w", (x0 - T, y0 - T, 0), (x0, y1 + T, CEIL), "blue")
    m.wall("room_wall_e", (x1, y0 - T, 0), (x1 + T, y1 + T, CEIL), "blue")
    m.wall("room_wall_s", (x0, y0 - T, 0), (x1, y0, CEIL), "blue")
    m.wall("room_wall_n", (x0, y1, 0), (x1, y1 + T, CEIL), "blue")

    # Floor around the pit opening: west apron (spawn side), east
    # strip, and the two side strips flanking the shaft.
    m.slab("floor_west", (x0, y0, px0, y1), -T, 0, "blue", "floor")
    m.slab("floor_east", (px1, y0, x1, y1), -T, 0, "blue", "floor")
    m.slab("floor_south", (px0, y0, px1, py0), -T, 0, "blue", "floor")
    m.slab("floor_north", (px0, py1, px1, y1), -T, 0, "blue", "floor")

    # Pit shaft (orange), sealed: four walls outside the shaft
    # rect from pit floor to z=0, pit floor slab below.
    m.box("pit_wall_w", (px0 - T, py0, PIT_FLOOR), (px0, py1, 0),
          "e2e/orange_wall")
    m.box("pit_wall_e", (px1, py0, PIT_FLOOR), (px1 + T, py1, 0),
          "e2e/orange_wall")
    m.box("pit_wall_s", (px0, py0 - T, PIT_FLOOR), (px1, py0, 0),
          "e2e/orange_wall")
    m.box("pit_wall_n", (px0, py1, PIT_FLOOR), (px1, py1 + T, 0),
          "e2e/orange_wall")
    m.slab("pit_floor", PIT, PIT_FLOOR - T, PIT_FLOOR, "orange", "floor")

    # Yellow trim lip framing the opening, 4 tall so a held
    # forward key steps over it and falls in.
    m.slab("lip_west", (px0 - T, py0 - T, px0, py1 + T), 0, 4,
           "yellow", "trim")
    m.slab("lip_east", (px1, py0 - T, px1 + T, py1 + T), 0, 4,
           "yellow", "trim")
    m.slab("lip_south", (px0, py0 - T, px1, py0), 0, 4, "yellow", "trim")
    m.slab("lip_north", (px0, py1, px1, py1 + T), 0, 4, "yellow", "trim")

    # Entities.
    m.spawn("spawn", (0, 0, 24), angle=0)
    m.entity("pit_hurt", "trigger_hurt",
             bounds=((px0, py0, PIT_FLOOR), (px1, py1, PIT_FLOOR + 64)),
             contents="trigger", material="common/trigger",
             properties={"dmg": 1000, "spawnflags": 8})
    m.light("light_spawn", (0, 0, 224), intensity=300)
    m.light("light_pit", (320, 0, 224), intensity=300)
    m.light("light_west", (-192, 0, 224), intensity=300)


def main():
    m = CaulkMap("t_hazard", HERE / "t_hazard.caulk.json")
    build(m)
    m.finish(
        HERE / "t_hazard.map",
        # Caulk's openarena pack does not declare trigger_hurt.
        allow_unknown={"trigger_hurt"},
        expect_census={
            "worldspawn": 1,
            "info_player_deathmatch": 1,
            "trigger_hurt": 1,
            "light": 3,
        })


if __name__ == "__main__":
    main()
